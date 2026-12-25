// Checks of the fast backend (`--backend fast`, PB05) and the wrappers that run the existing suites on it.
//
//   node tests/fast_backend.mjs [COMPILER]          the checks of the option table, hello, traps, determinism,
//                                                   the symbols of an object and the cache
//   node tests/fast_backend.mjs programs [COMPILER] builds every project of examples/ and tests/fixtures/ with both
//                                                   backends at -O0, runs them, and compares output and status
//   node tests/fast_backend.mjs inventory [COMPILER] translates the -O0 IR of the same projects and groups the
//                                                   constructs the translator rejects (E2002) by reason
//   node tests/fast_backend.mjs debug [COMPILER]    builds the same projects with -g on both backends, has
//                                                   llvm-dwarfdump verify the fast one and compares the source
//                                                   lines of each function with the LLVM backend's
//   (FAST_DEBUG=1 makes the programs and inventory modes build with -g too.)
//   node tests/fast_backend.mjs wrapper DIR         writes DIR/clang, a stand-in for TSUZURI_CLANG that
//                                                   translates the -O0 LLVM IR it is asked to compile (route B)
//                                                   and DIR/tsuzuri, a stand-in for the compiler that adds
//                                                   --backend fast to -O0 builds (route A)
//   node tests/fast_backend.mjs parity SUITE[=ARG,..]... runs tests/SUITE.mjs with both wrappers and reports how many
//                                                   compiles were translated, which fell back, and why
//
// The binaries come from `cargo build --release --features fast-backend`: target/release/tsuzuri and
// target/release/tz-fast-cc (override with TSUZURI_BIN and TSUZURI_FAST_CC).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  appendFileSync, chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync,
  rmSync, statSync, symlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { artifactFingerprint } from "../benchmarks/metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const self = fileURLToPath(import.meta.url);
const windows = process.platform === "win32";
const executable = windows ? ".exe" : "";
const nmTool = windows ? (process.env.TSUZURI_NM ?? "llvm-nm") : "nm";
const nmArgs = windows ? ["--defined-only", "-g"] : ["-g", "-U"];
const isInternalCoffPool = (sym) => sym.startsWith("$tz.weak.") || sym.startsWith("tz.weak.") || /^__(?:xmm|ymm|zmm|real)@/.test(sym);

function binary(name, variable) {
  if (process.env[variable]) return process.env[variable];
  for (const profile of ["release", "debug"]) {
    const candidate = join(root, "target", profile, `${name}${executable}`);
    if (existsSync(candidate)) return candidate;
  }
  return join(root, "target", "release", `${name}${executable}`);
}

// ---- the clang stand-in (route B) ----

// A compile that the translator may take: only -O0 (or no level) of the host's own target, without
// the options that ask Clang for something the IR text does not carry.
const REFUSED = [/^-O[123sz]$/, /^-Ofast$/, /^--target/, /^-target$/, /^-fsanitize/, /^-mcpu/, /^-march/,
  /^-mavx/, /^-msse/, /^-flto/, /^-emit-llvm$/, /^-S$/, /^-E$/, /^-fprofile/, /^-mf16c/, /^-mfma/, /^-mavx512fp16/,
  /^-fstack-usage$/, /^-save-temps/];

function log(event) {
  if (process.env.FAST_LOG) appendFileSync(process.env.FAST_LOG, `${JSON.stringify(event)}\n`);
}

function clangWrapper(args) {
  const real = process.env.FAST_REAL_CLANG ?? "clang";
  const passthrough = (reason) => {
    log({ event: "passthrough", reason });
    const result = spawnSync(real, args, { stdio: "inherit" });
    process.exit(result.status ?? 1);
  };
  const inputs = args.filter((arg, index) => arg.endsWith(".ll") && args[index - 1] !== "-o" && existsSync(arg));
  if (inputs.length === 0) return passthrough("no IR input");
  // A compile for wasm32 (D13) is the translator's too, unless it asks for threads, SIMD or debug information.
  const wasm = args.includes("--target=wasm32-unknown-unknown");
  const refused = args.find((arg) => REFUSED.some((pattern) => pattern.test(arg)) && !(wasm && arg === "--target=wasm32-unknown-unknown"))
    ?? (wasm ? args.find((arg) => ["-matomics", "-msimd128", "-g"].includes(arg)) : undefined);
  if (refused) return passthrough(`option ${refused}`);
  if (args.some((arg) => /^-O[0-9]$/.test(arg) && arg !== "-O0")) return passthrough("optimized");
  const work = join(process.env.FAST_WORK ?? dirname(self), `fast-wrapper-${process.pid}`);
  mkdirSync(work, { recursive: true });
  const rewritten = [];
  const translated = new Map();
  for (const input of inputs) {
    const object = join(work, `${translated.size}-${basename(input, ".ll")}.o`);
    const started = process.hrtime.bigint();
    const result = spawnSync(process.env.FAST_CC, [input, "-o", object, ...(wasm ? ["--target", "wasm32"] : [])], { encoding: "utf8" });
    const ms = Number((process.hrtime.bigint() - started) / 1_000_000n);
    if (result.status !== 0) {
      const reason = (result.stderr || String(result.error)).trim().split("\n")[0];
      log({ event: "fallback", input, reason, ms });
      rmSync(work, { recursive: true, force: true });
      const direct = spawnSync(real, args, { stdio: "inherit" });
      process.exit(direct.status ?? 1);
    }
    log({ event: "translated", input, ms });
    translated.set(input, object);
  }
  for (let index = 0; index < args.length; index++) {
    const arg = args[index];
    if (arg === "-x" && args[index + 1] === "ir") {
      index++;
      continue;
    }
    rewritten.push(translated.get(arg) ?? arg);
  }
  const compileOnly = rewritten.includes("-c");
  const status = (() => {
    const sources = rewritten.filter((arg, index) => /\.(c|cc|cpp|o|a|ll)$/.test(arg) && rewritten[index - 1] !== "-o");
    if (compileOnly && sources.length === 1 && translated.size === 1) {
      copyFileSync(sources[0], rewritten[rewritten.indexOf("-o") + 1]);
      return 0;
    }
    return spawnSync(real, rewritten, { stdio: "inherit" }).status ?? 1;
  })();
  rmSync(work, { recursive: true, force: true });
  process.exit(status);
}

// ---- the compiler stand-in (route A) ----

function compilerWrapper(args) {
  const real = process.env.FAST_REAL_TSUZURI;
  const others = ["check", "doc", "fmt", "test", "bench", "lsp", "repl", "script", "new", "fetch", "publish", "api-diff", "bindgen", "toolchain"];
  const action = ["build", "run"].includes(args[0]) ? args[0]
    : args[0] && !args[0].startsWith("-") && !others.includes(args[0]) ? "build" : undefined;
  // The build is one that the fast backend takes, whatever its optimization level: a native executable or object,
  // or a wasm32 module or object without SIMD, threads, WASI or debug information.
  const targets = (list) => list.flatMap((arg, index) => (arg === "--target" ? [list[index + 1] === "wasm32-unknown-unknown" ? "wasm32" : list[index + 1]] : []));
  const takes = (list) => action !== undefined && !list.includes("--backend")
    && !list.some((arg) => REFUSED.some((pattern) => pattern.test(arg) && arg !== "--target"))
    && !list.includes("--version") && !list.includes("--help") && !list.includes("-h")
    && !list.some((arg) => ["--cpu", "--wasm-feature", "--wasm-host", "--wasm-opt", "--profile"].includes(arg))
    && targets(list).every((target) => target === "native" || target === "wasm32")
    && !(targets(list).includes("wasm32") && list.some((arg) => ["-g", "--debug-info"].includes(arg)))
    && !list.some((arg, index) => arg === "--emit" && !(targets(list).includes("wasm32") ? ["wasm", "object"] : ["exe", "object"]).includes(list[index + 1]));
  const optimized = args.some((arg) => /^-O[123sz]$/.test(arg)) || !args.includes("-O0");
  const eligible = !optimized && takes(args);
  // FAST_FORCE=1 also runs the optimized builds of a suite on the fast backend, at -O0, to see that its
  // programs still do what the suite expects. A suite that asserts on the optimized code then fails.
  const without = args.filter((arg) => !/^-O([0-3sz]|fast)$/.test(arg));
  const forced = !eligible && Boolean(process.env.FAST_FORCE) && takes(without);
  // The option goes before a `--` that ends the options.
  const withBackend = (list, added) => {
    const separator = list.indexOf("--");
    const options = [...added, "--backend", "fast"];
    return separator < 0 ? [...list, ...options] : [...list.slice(0, separator), ...options, ...list.slice(separator)];
  };
  const forwarded = eligible ? withBackend(args, []) : forced ? withBackend(without, ["-O0"]) : args;
  log({ event: eligible || forced ? "fast-build" : "llvm-build", args: args.join(" ") });
  const result = spawnSync(real, forwarded, { stdio: "inherit" });
  process.exit(result.status ?? 1);
}

function writeWrappers(directory) {
  mkdirSync(directory, { recursive: true });
  const realClang = process.env.TSUZURI_CLANG ?? "clang";
  const environment = [
    `FAST_REAL_CLANG=${JSON.stringify(realClang)}`,
    `FAST_CC=${JSON.stringify(binary("tz-fast-cc", "TSUZURI_FAST_CC"))}`,
    `FAST_REAL_TSUZURI=${JSON.stringify(binary("tsuzuri", "TSUZURI_BIN"))}`,
    `FAST_WORK=${JSON.stringify(directory)}`,
    `FAST_LOG=${JSON.stringify(join(directory, "wrapper.log"))}`,
  ].join(" ");
  writeFileSync(join(directory, "clang"), `#!/bin/sh\nexec env ${environment} node ${JSON.stringify(self)} __clang "$@"\n`);
  writeFileSync(join(directory, "tsuzuri"), `#!/bin/sh\nexec env ${environment} node ${JSON.stringify(self)} __tsuzuri "$@"\n`);
  chmodSync(join(directory, "clang"), 0o755);
  chmodSync(join(directory, "tsuzuri"), 0o755);
  // A suite that looks for the LLVM tools next to TSUZURI_CLANG finds them here.
  const bins = [dirname(realpathSync(spawnSync("which", [realClang], { encoding: "utf8" }).stdout.trim() || realClang)),
    "/opt/homebrew/opt/llvm@21/bin", "/opt/homebrew/opt/llvm/bin", "/usr/local/opt/llvm/bin"];
  for (const bin of bins) {
    if (!existsSync(bin)) continue;
    for (const name of readdirSync(bin)) {
      if (!/^(llvm-|opt$|llc$|lld|ld\.lld|wasm-ld|clang-)/.test(name) && name !== "clang++") continue;
      const link = join(directory, name);
      if (!existsSync(link)) symlinkSync(join(bin, name), link);
    }
  }
  return directory;
}

function summarize(logFile) {
  const counts = { translated: 0, fallback: 0, passthrough: 0, "fast-build": 0, "llvm-build": 0 };
  const reasons = new Map();
  if (!existsSync(logFile)) return { counts, reasons };
  for (const line of readFileSync(logFile, "utf8").split("\n")) {
    if (!line) continue;
    const event = JSON.parse(line);
    counts[event.event] = (counts[event.event] ?? 0) + 1;
    if (event.event === "fallback") reasons.set(event.reason, (reasons.get(event.reason) ?? 0) + 1);
  }
  return { counts, reasons };
}

function parity(suites) {
  const directory = join(root, "target", "fast-parity");
  rmSync(directory, { recursive: true, force: true });
  writeWrappers(directory);
  let failed = 0;
  for (const entry of suites) {
    // `suite=arg,arg` passes those arguments instead of the compiler, to a suite that builds with Clang alone.
    const [suite, given] = entry.split("=");
    const logFile = join(directory, "wrapper.log");
    rmSync(logFile, { force: true });
    const started = Date.now();
    const result = spawnSync("node", [join(root, "tests", `${suite}.mjs`), ...(given === undefined ? [join(directory, "tsuzuri")] : given.split(","))], {
      cwd: root, stdio: ["ignore", "pipe", "pipe"], encoding: "utf8", maxBuffer: 1 << 28,
      env: { ...process.env, TSUZURI_CLANG: join(directory, "clang") },
    });
    const { counts, reasons } = summarize(logFile);
    console.log(`${suite}: ${result.status === 0 ? "pass" : "FAIL"} ${((Date.now() - started) / 1000).toFixed(1)}s translated=${counts.translated} fallback=${counts.fallback} fast-build=${counts["fast-build"]} llvm-build=${counts["llvm-build"]}`);
    for (const [reason, count] of reasons) console.log(`  fallback x${count}: ${reason}`);
    if (result.status !== 0) {
      failed++;
      console.log(`${result.stdout.split("\n").slice(-30).join("\n")}\n${result.stderr.split("\n").slice(-30).join("\n")}`);
    }
  }
  process.exit(failed === 0 ? 0 : 1);
}

// ---- the checks of the default mode ----

function session(compilerArgument) {
  const compiler = resolve(compilerArgument ?? binary("tsuzuri", "TSUZURI_BIN"));
  const work = mkdtempSync(join(tmpdir(), "tsuzuri-fast-backend-"));
  const cache = join(work, "cache");
  const execute = (program, args, { cwd = root, env = {}, timeout = 300_000 } = {}) => {
    const result = spawnSync(program, args, {
      cwd, encoding: "utf8", timeout, maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "pipe"],
      env: { ...process.env, TSUZURI_CACHE_DIR: cache, ...env },
    });
    if (result.error && result.error.code !== "ETIMEDOUT") throw result.error;
    return result;
  };
  const cli = (args, options) => {
    const result = execute(compiler, args, options);
    assert.equal(result.status, 0, `${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
    return result;
  };
  const entries = () => (existsSync(cache) ? readdirSync(cache) : []).filter((name) => /^[0-9a-f]{64}$/.test(name));
  return { compiler, work, cache, execute, cli, entries };
}

// What a run of a program shows to its user.
const observe = ({ status, signal, stdout, stderr }) => ({ status, signal, stdout, stderr });

function checks(compilerArgument) {
  const { compiler, work, execute, cli, entries } = session(compilerArgument);
  const hello = join(root, "examples", "hello");
  const functional = join(root, "examples", "functional");
  const rejects = (args, message, status = 2) => {
    const result = execute(compiler, args);
    assert.equal(result.status, status, `${args.join(" ")}\n${result.stderr}`);
    assert.match(result.stderr, /error\[E2000\]/, args.join(" "));
    assert.ok(result.stderr.includes(message), `${args.join(" ")}\n${result.stderr}`);
  };
  const step = (name, body) => {
    body();
    console.log(`ok ${name}`);
  };
  try {
    step("the option table", () => {
      const fast = ["build", hello, "--backend", "fast", "-o", join(work, "x")];
      for (const flag of ["-O1", "-O2", "-O3", "-Os", "-Oz"]) {
        rejects([...fast, flag], `--backend fast supports only -O0; remove ${flag} or use --backend llvm`);
      }
      const native = "--backend fast supports only the native target and wasm32; use --backend llvm for";
      rejects([...fast, "--target", "wasm64"], `${native} wasm64`);
      rejects([...fast, "--target", "x86_64-pc-windows-msvc"], `${native} --target x86_64-pc-windows-msvc`);
      for (const emit of ["llvm", "header", "wgsl", "wgsl-relaxed", "spirv", "spirv-relaxed", "shared", "bitcode"]) {
        rejects([...fast, "--emit", emit], `--backend fast produces only exe and object outputs; use --backend llvm for --emit ${emit}`);
      }
      // A combination that the LLVM backend rejects too is reported as it does: `--backend llvm` is no way out of it.
      rejects([...fast, "--emit", "bindings-js"], "'--emit bindings-js' requires '--target wasm32'");
      rejects([...fast, "--emit", "wasm"], "'--emit wasm' requires '--target wasm32'");
      rejects([...fast, "--target", "wasm32", "--emit", "exe"], "'--emit exe' requires '--target native'");
      // wasm32 modules and objects are translated too (D13); what changes the code or the link beyond that is refused.
      const wasm = [...fast, "--target", "wasm32"];
      const wasmOption = (option) => `--backend fast does not support ${option} for wasm32; remove it or use --backend llvm`;
      rejects([...wasm, "--emit", "llvm"], "--backend fast produces only wasm and object outputs for wasm32; use --backend llvm for --emit llvm");
      rejects([...wasm, "--wasm-feature", "simd128"], wasmOption("--wasm-feature simd128"));
      rejects([...wasm, "--wasm-feature", "threads"], wasmOption("--wasm-feature threads"));
      rejects([...wasm, "--wasm-host", "wasi"], wasmOption("--wasm-host"));
      rejects([...wasm, "--wasm-opt"], wasmOption("--wasm-opt"));
      rejects([...wasm, "-g"], wasmOption("-g"));
      const unsupported = (option) => `--backend fast does not support ${option} yet; remove it or use --backend llvm`;
      rejects([...fast, "--cpu", "native"], unsupported("--cpu native"));
      const profile = "--backend fast cannot instrument or optimize with a profile; use --backend llvm with --profile-generate and --profile-use";
      rejects([...fast, "--profile-generate", join(work, "profiles")], profile);
      rejects([...fast, "--profile-use", join(work, "none.profdata")], profile);
      rejects(["build", hello, "--backend", "gcc"], "backend must be 'llvm' or 'fast'");
      rejects(["build", hello, "--backend"], "--backend needs a value");
      rejects(["build", hello, "--backend", "fast", "--backend", "llvm"], "backend specified more than once");
      for (const action of ["check", "doc", "fmt"]) {
        rejects([action, hello, "--backend", "fast"], "--backend applies only to build, run, and test");
      }
      // `tsuzuri test` runs the native tests with the fast backend, and the wasm32 tests only with Clang (it exits 1 like
      // the other errors of the test runner).
      rejects(["test", hello, "--target", "wasm32", "--backend", "fast"], "--backend fast tests only the native target; use --backend llvm to test a WebAssembly target", 1);
    });

    const probe = execute(compiler, ["build", hello, "--backend", "fast", "-o", join(work, `probe${executable}`)]);
    if (probe.status !== 0) {
      // A compiler built without the feature, or a host without a translator, says so and nothing else.
      assert.equal(probe.status, 2, probe.stderr);
      assert.match(probe.stderr, /error\[E2000\]: (this tsuzuri was built without the fast backend|--backend fast is not available on)/, probe.stderr);
      console.log("skipped the rest: this compiler has no fast backend for this host");
      return;
    }
    assert.equal(probe.stderr, "", "a fast build prints nothing (no linker warnings)");

    step("hello builds and runs the same", () => {
      const llvm = join(work, `hello.llvm${executable}`);
      const fast = join(work, `hello.fast${executable}`);
      const auto = join(work, `hello.auto${executable}`);
      cli(["build", hello, "-O0", "--backend", "llvm", "-o", llvm]);
      const built = cli(["build", hello, "-O0", "--backend", "fast", "-o", fast]);
      const autoBuilt = cli(["build", hello, "-O0", "--no-cache", "-o", auto], { env: { TSUZURI_TIME_PASSES: "1" } });
      assert.equal(built.stderr, "");
      const report = JSON.parse(autoBuilt.stderr.trim().split("\n").at(-1));
      assert.ok(report.phases.some((p) => p.name === "tool.backend.fast"), `default -O0 must run in-process fast backend: ${autoBuilt.stderr}`);
      const expected = observe(execute(llvm, []));
      assert.equal(expected.status, 0, expected.stderr);
      assert.deepEqual(observe(execute(fast, [])), expected);
      assert.deepEqual(observe(execute(auto, [])), expected);
      assert.ok(windows || (statSync(fast).mode & 0o100), "the output is executable");
      const viaRun = cli(["run", hello, "--backend", "fast"]);
      assert.equal(viaRun.stdout, expected.stdout);
    });

    step("a trap reports the same site and ends the same way", () => {
      const project = join(work, "trap");
      mkdirSync(project);
      writeFileSync(join(project, "Main.tz"), `def pick :: [i64] -> i64 -> i64 = \\xs i -> xs[i]

def main :: unit -> i32 = \\() ->
    let xs = [1, 2, 3]
    do! IO.puts (pick xs 1)
    do! IO.puts (pick xs 7)
    0
`);
      const programs = {};
      for (const backend of ["llvm", "fast"]) {
        const output = join(work, `trap.${backend}${executable}`);
        // A build from several codegen units numbers the trap sites by content, not densely as the fast backend does.
        cli(["build", project, "-O0", "--backend", backend, "--trap-info", "-o", output], { env: { TSUZURI_CODEGEN_UNITS: "single" } });
        programs[backend] = output;
      }
      const expected = observe(execute(programs.llvm, [], { cwd: project }));
      assert.ok(expected.signal !== null || expected.status !== 0, "the program traps");
      assert.match(expected.stderr, /index out of bounds at .*Main\.tz:1:44/);
      assert.equal(expected.stdout.replaceAll("\r\n", "\n"), "2\n");
      assert.deepEqual(observe(execute(programs.fast, [], { cwd: project })), expected);
      assert.deepEqual(readFileSync(`${programs.fast}.trap.json`), readFileSync(`${programs.llvm}.trap.json`));
      // `run` reports the same E2005 with the signal and the source location.
      const viaRun = (backend) => observe(execute(compiler, ["run", project, "-O0", "--backend", backend]));
      const reported = viaRun("llvm");
      assert.equal(reported.status, 1);
      if (windows) {
        assert.match(reported.stderr, /error\[E2005\]: program terminated with exit code: 0xc000001d/);
      } else {
        // The signal of a trap is SIGTRAP on AArch64 (`brk`) and SIGILL on x86-64 (`ud2`).
        assert.match(reported.stderr, /error\[E2005\]: program terminated with signal: \d+ \((SIGTRAP|SIGILL)\)/);
      }
      assert.deepEqual(viaRun("fast"), reported);

      // Non-leaf Domain.run trap recovery: default -O0 builds and recovers on every host (routing
      // Windows ARM64 through LLVM unwind tables), while explicit --backend fast executes on hosts
      // with unwind support and reports E2002 on Windows ARM64.
      const domainProj = join(work, "domain-recovery");
      mkdirSync(domainProj, { recursive: true });
      writeFileSync(join(domainProj, "Main.tz"), [
        "def leaf :: [i64] -> i64 -> i64 = \\xs i -> xs[i]",
        "def middle :: [i64] -> i64 -> i64 = \\xs i -> leaf xs i + 10",
        "def main :: unit -> i32 = \\() ->",
        "    let caught = match Domain.run (\\() -> middle [1, 2] 9) with | Result.Ok _ -> 0 | Result.Error _ -> 1",
        "    let ok = match Domain.run (\\() -> middle [1, 2] 1) with | Result.Ok v -> v | Result.Error _ -> 0",
        "    do! IO.puts $\"{caught}:{ok}\"",
        "    0",
        "",
      ].join("\n"));
      const domainDefault = join(work, `domain.default${executable}`);
      cli(["build", domainProj, "-O0", "-o", domainDefault]);
      assert.equal(execute(domainDefault, [], { cwd: domainProj }).stdout.replaceAll("\r\n", "\n"), "1:12\n");
      const domainFast = join(work, `domain.fast${executable}`);
      if (windows && process.arch === "arm64") {
        const res = execute(compiler, ["build", domainProj, "-O0", "--backend", "fast", "-o", domainFast]);
        assert.notEqual(res.status, 0);
        assert.match(res.stderr, /E2002[\s\S]*Domain\.run or trap-return recovery on Windows ARM64/);
      } else {
        cli(["build", domainProj, "-O0", "--backend", "fast", "-o", domainFast]);
        assert.equal(execute(domainFast, [], { cwd: domainProj }).stdout.replaceAll("\r\n", "\n"), "1:12\n");
      }
    });

    const pureLib = join(work, "pure-lib");
    mkdirSync(pureLib, { recursive: true });
    writeFileSync(join(pureLib, "Main.tz"), [
      "record Pair { left: i64, right: i64 }",
      "export def add_pair :: Pair -> i64",
      "fn add_pair p = p.left + p.right",
      "export def scale_text :: ref string -> i64 -> i64",
      "fn scale_text s k = s.length * k",
      "export def copy_text :: ref string -> string",
      "fn copy_text s = strdup s",
      "export def rec fib :: i64 -> i64",
      "fn rec fib n = if n <= 1 then n else fib (n - 1) + fib (n - 2)",
      "export def wide_div :: i64 -> i64 -> i64",
      "fn wide_div a b = (((a as i128) * 1000000007i128) / (b as i128)) as i64",
      "",
    ].join("\n"));
    step("the object does not depend on the number of threads", () => {
      const objTargets = windows ? [["pure-lib", pureLib]] : [["hello", hello], ["functional", functional]];
      for (const [name, project] of objTargets) {
        const build = (label, threads) => {
          const object = join(work, `${name}-${label}.o`);
          cli(["build", project, "-O0", "--backend", "fast", "--emit", "object", "--no-cache", "-o", object], { env: { TSUZURI_THREADS: threads } });
          return readFileSync(object);
        };
        const single = build("one", "1");
        assert.ok(single.length > 1000, name);
        assert.ok(single.equals(build("eight", "8")), `${name}: 1 and 8 threads`);
        assert.ok(single.equals(build("again", "1")), `${name}: the same threads twice`);
      }
      // The linked program is the same too.
      const link = (label, threads) => {
        const output = join(work, `hello-${label}${executable}`);
        cli(["build", hello, "-O0", "--backend", "fast", "--no-cache", "-o", output], { env: { TSUZURI_THREADS: threads } });
        return artifactFingerprint(output);
      };
      assert.equal(link("exe-1", "1"), link("exe-8", "8"), "the executable depends on the threads");
    });

    step("the object exports the symbols of the LLVM object", () => {
      const symTarget = windows ? pureLib : functional;
      const names = (backend) => {
        const object = join(work, `symbols-${backend}.o`);
        cli(["build", symTarget, "-O0", "--backend", backend, "--emit", "object", "-o", object]);
        const listed = execute(nmTool, [...nmArgs, object]);
        assert.equal(listed.status, 0, listed.stderr);
        return listed.stdout.split(/\r?\n/).map((line) => line.trim().split(/\s+/)).filter((fields) => fields.length >= 2)
          .map((fields) => fields.at(-1)).filter((sym) => !isInternalCoffPool(sym)).sort();
      };
      const expected = names("llvm");
      assert.ok(expected.length >= 5, expected.join(" "));
      assert.deepEqual(names("fast"), expected);
    });

    step("the allocators, freestanding objects and trap-mode return build what the LLVM backend builds", () => {
      const optTarget = windows ? pureLib : join(root, "tests", "fixtures", "host_abi");
      const exports = (args) => {
        const object = join(work, `options-${args.join("")}.o`);
        cli(["build", optTarget, "-O0", ...args, "--emit", "object", "-o", object]);
        const listed = execute(nmTool, [...nmArgs, object]);
        assert.equal(listed.status, 0, listed.stderr);
        return listed.stdout.split(/\r?\n/).map((line) => line.trim().split(/\s+/)).filter((fields) => fields.length >= 2)
          .map((fields) => fields.at(-1)).filter((sym) => !isInternalCoffPool(sym)).sort();
      };
      const optSets = windows
        ? [["--allocator", "small"], ["--allocator", "counting"], ["--freestanding", "--allocator", "host"]]
        : [["--allocator", "small"], ["--allocator", "counting"], ["--freestanding", "--allocator", "host"], ["--trap-mode", "return"]];
      for (const options of optSets) {
        const expected = exports(["--backend", "llvm", ...options]);
        assert.ok(expected.length >= 5, options.join(" "));
        assert.deepEqual(exports([...options, "--backend", "fast"]), expected, options.join(" "));
      }
      if (windows) {
        rejects(["build", pureLib, "-O0", "--trap-mode", "return", "--emit", "object", "--backend", "fast", "-o", join(work, "trapret.o")], "--backend fast does not support --trap-mode return with --emit object on Windows");
      }
      const llvm = join(work, `small.llvm${executable}`);
      const fast = join(work, `small.fast${executable}`);
      cli(["build", hello, "-O0", "--backend", "llvm", "--allocator", "small", "-o", llvm]);
      cli(["build", hello, "-O0", "--allocator", "small", "--backend", "fast", "-o", fast]);
      assert.deepEqual(observe(execute(fast, [], { cwd: hello })), observe(execute(llvm, [], { cwd: hello })));

      // PM25: fixed-point small/wide, exponent, and shortest+ format spec entry points agree between fast and LLVM at -O0.
      const fmtDir = join(work, "pm25-format-specs");
      mkdirSync(fmtDir, { recursive: true });
      writeFileSync(join(fmtDir, "Main.tz"), [
        "def main :: unit -> i32 = \\() ->",
        "    let x = 1.23456789",
        "    let neg0 = -0.0",
        '    do! IO.puts $"{x:.6f}|{x:.23f}|{x:.3e}|{x:+}|{neg0:.6f}"',
        "    0",
        "",
      ].join("\n"));
      const fmtLlvm = join(work, `pm25-fmt.llvm${executable}`);
      const fmtFast = join(work, `pm25-fmt.fast${executable}`);
      cli(["build", fmtDir, "-O0", "--backend", "llvm", "-o", fmtLlvm]);
      cli(["build", fmtDir, "-O0", "--backend", "fast", "-o", fmtFast]);
      const fmtObs = observe(execute(fmtFast, []));
      assert.deepEqual(fmtObs, observe(execute(fmtLlvm, [])));
      assert.match(fmtObs.stdout, /^1\.234568\|1\.23456788999999989009382\|1\.235e0\|\+1\.23456789\|-0\.000000\r?\n$/);
    });

    step("the cache keeps the backends apart", () => {
      // A program of its own, so that no earlier step has put its key in the cache.
      const project = join(work, "cache-project");
      mkdirSync(project);
      writeFileSync(join(project, "Main.tz"), `def rec sum :: i64 -> i64 -> i64 = \\n total ->
    if n <= 0 {
        total
    } else {
        sum (n - 1) (total + n)
    }

def main :: unit -> i32 = \\() ->
    do! IO.puts (sum 99 0)
    0
`);
      const build = (backend, label) => {
        const output = join(work, `cache-${label}${executable}`);
        cli(["build", project, "-O0", ...(backend ? ["--backend", backend] : []), "-o", output]);
        return readFileSync(output);
      };
      const before = entries().length;
      const autoO0 = build(undefined, "auto-1");
      assert.equal(entries().length, before + 1);
      const llvm = build("llvm", "llvm-1");
      assert.equal(entries().length, before + 2, "explicit --backend llvm is a different key from default -O0");
      assert.ok(!autoO0.equals(llvm), "default -O0 uses the fast backend, not the LLVM artifact");
      const fast = build("fast", "fast-1");
      assert.equal(entries().length, before + 3, "explicit --backend fast has its own key");
      assert.ok(!fast.equals(llvm), "the fast build is not the LLVM artifact");
      assert.ok(build(undefined, "auto-2").equals(autoO0), "a second default -O0 build hits the cache");
      assert.ok(build("llvm", "llvm-2").equals(llvm), "a second --backend llvm build hits the cache");
      assert.ok(build("fast", "fast-2").equals(fast), "a second --backend fast build hits the cache");
      assert.equal(entries().length, before + 3);
      assert.equal(execute(join(work, `cache-auto-2${executable}`), []).stdout.replaceAll("\r\n", "\n"), "4950\n");
      assert.equal(execute(join(work, `cache-fast-2${executable}`), []).stdout.replaceAll("\r\n", "\n"), "4950\n");

      // PB42: an unsupported IR construct (by-value multi-word @c_layout extern) falls back cleanly
      // to Backend::Llvm under default -O0 while preserving E2002 under explicit --backend fast.
      const fallbackDir = join(work, "auto-fallback");
      mkdirSync(fallbackDir, { recursive: true });
      writeFileSync(join(fallbackDir, "Main.tz"), [
        "@c_layout",
        "record P2D { x: f64, y: f64 }",
        "extern def host_p2d :: unit -> P2D",
        "export def call_p2d :: f64 = (host_p2d ()).x",
        "",
      ].join("\n"));
      const fallbackAuto = execute(compiler, ["build", fallbackDir, "-O0", "--emit", "object", "-o", join(work, "fb-auto.o")]);
      assert.equal(fallbackAuto.status, 0, `default -O0 must fall back to LLVM cleanly:\n${fallbackAuto.stderr}`);
      const fallbackExplicit = execute(compiler, ["build", fallbackDir, "-O0", "--backend", "fast", "--emit", "object", "-o", join(work, "fb-fast.o")]);
      assert.equal(fallbackExplicit.status, 1, "explicit --backend fast must still fail with E2002");
      assert.match(fallbackExplicit.stderr, /error\[E2002\]/);

      {
        // PB09 + PB24: `--backend fast` splits into cached units, rebuilds only edited modules, and preserves cross-unit tail calls.
        const splitProject = join(work, "split-fast");
        const splitCache = join(work, "split-fast-cache");
        mkdirSync(splitProject, { recursive: true });
        writeFileSync(join(splitProject, "Alpha.tz"), [
          "def rec even_n :: i64 -> i64",
          "fn rec even_n n = if n == 0 then 1 else Beta.odd_n (n - 1)",
          "",
        ].join("\n"));
        writeFileSync(join(splitProject, "Beta.tz"), [
          "def rec odd_n :: i64 -> i64",
          "fn rec odd_n n = if n == 0 then 0 else Alpha.even_n (n - 1)",
          "",
        ].join("\n"));
        writeFileSync(join(splitProject, "Gamma.tz"), "def offset :: unit -> i64\nfn offset _unit = 41\n");
        writeFileSync(join(splitProject, "Main.tz"), [
          "def main :: unit -> i32 = \\() ->",
          "    do! IO.puts (Alpha.even_n 2000000 + Gamma.offset ())",
          "    0",
          "",
        ].join("\n"));
        const splitUnits = () => {
          const dir = join(splitCache, "units");
          return existsSync(dir) ? readdirSync(dir).filter((name) => /^[0-9a-f]{64}$/.test(name)) : [];
        };
        const out1 = join(work, `split-fast-1${executable}`);
        cli(["build", splitProject, "-O0", "--backend", "fast", "-o", out1], {
          env: { TSUZURI_CACHE_DIR: splitCache, TSUZURI_CODEGEN_UNITS: "split" },
        });
        assert.equal(execute(out1, []).stdout.replaceAll("\r\n", "\n"), "42\n");
        const coldCount = splitUnits().length;
        assert.ok(coldCount >= 4, `expected split fast units in cache, got ${coldCount}`);
        writeFileSync(join(splitProject, "Gamma.tz"), "def offset :: unit -> i64\nfn offset _unit = 99\n");
        const out2 = join(work, `split-fast-2${executable}`);
        cli(["build", splitProject, "-O0", "--backend", "fast", "-o", out2], {
          env: { TSUZURI_CACHE_DIR: splitCache, TSUZURI_CODEGEN_UNITS: "split" },
        });
        assert.equal(execute(out2, []).stdout.replaceAll("\r\n", "\n"), "100\n");
        assert.equal(splitUnits().length, coldCount + 1, "editing Gamma.tz should add only one fast unit");
        const outLlvm = join(work, `split-llvm-2${executable}`);
        cli(["build", splitProject, "-O0", "--backend", "llvm", "-o", outLlvm], {
          env: { TSUZURI_CACHE_DIR: splitCache, TSUZURI_CODEGEN_UNITS: "split" },
        });
        assert.equal(execute(outLlvm, []).stdout.replaceAll("\r\n", "\n"), "100\n");
      }
    });

    step("wasm32 modules and objects: the same behavior, imports and exports, whatever the threads", () => {
      const output = (backend, label, extra = [], env = {}) => {
        const file = join(work, `wasm-${label}.wasm`);
        cli(["build", hello, "--target", "wasm32", "-O0", ...(backend ? ["--backend", backend] : []), ...extra, "-o", file], { env });
        return file;
      };
      const behavior = (file) => {
        const result = spawnSync(process.execPath, [self, "__wasmrun", file], { encoding: "utf8", timeout: 60_000 });
        assert.equal(result.status, 0, result.stderr);
        return wasmBehavior(JSON.parse(result.stdout));
      };
      const autoWasm = output(undefined, "auto");
      const llvm = output("llvm", "llvm");
      const fast = output("fast", "fast");
      assert.equal(behavior(fast), behavior(llvm));
      assert.equal(behavior(autoWasm), behavior(llvm));
      assert.ok(behavior(fast).includes("write 1 5050"), behavior(fast));

      // PB09 wasm32: multi-module program passing/returning aggregates (`string`) builds from split
      // cached wasm units without falling back to whole-module compilation, and editing one module
      // adds only one wasm unit to `<cache>/units/`.
      {
        const wSplit = join(work, "wasm-split-fast");
        const wCache = join(work, "wasm-split-cache");
        mkdirSync(wSplit, { recursive: true });
        writeFileSync(join(wSplit, "Words.tz"), "def greet :: string -> string\nfn greet s = \"hi:\" + s\n");
        writeFileSync(join(wSplit, "Suffix.tz"), "def tail :: unit -> string\nfn tail _u = \"!\"\n");
        writeFileSync(join(wSplit, "Main.tz"), [
          "def main :: unit -> i32 = \\() ->",
          "    do! IO.puts (Words.greet \"tz\" + Suffix.tail ())",
          "    0",
          "",
        ].join("\n"));
        const wUnits = () => {
          const dir = join(wCache, "units");
          return existsSync(dir) ? readdirSync(dir).filter((name) => /^[0-9a-f]{64}$/.test(name)) : [];
        };
        const w1 = join(work, "wasm-split-1.wasm");
        cli(["build", wSplit, "--target", "wasm32", "-O0", "--backend", "fast", "-o", w1], {
          env: { TSUZURI_CACHE_DIR: wCache, TSUZURI_CODEGEN_UNITS: "split" },
        });
        assert.ok(behavior(w1).includes("hi:tz!"), behavior(w1));
        const wCold = wUnits().length;
        assert.ok(wCold >= 3, `expected wasm32 split fast units in <cache>/units/, got ${wCold}`);
        writeFileSync(join(wSplit, "Suffix.tz"), "def tail :: unit -> string\nfn tail _u = \"?\"\n");
        const w2 = join(work, "wasm-split-2.wasm");
        cli(["build", wSplit, "--target", "wasm32", "-O0", "--backend", "fast", "-o", w2], {
          env: { TSUZURI_CACHE_DIR: wCache, TSUZURI_CODEGEN_UNITS: "split" },
        });
        assert.ok(behavior(w2).includes("hi:tz?"), behavior(w2));
        assert.equal(wUnits().length, wCold + 1, "editing Suffix.tz should add only one wasm32 fast unit");
      }
      // The same module whatever the number of threads, with the runtime in the IR or as objects.
      for (const extra of [[], ["--no-cache"], ["--emit", "object"]]) {
        const one = output("fast", `one${extra.join("")}`, extra, { TSUZURI_THREADS: "1" });
        const eight = output("fast", `eight${extra.join("")}`, extra, { TSUZURI_THREADS: "8" });
        assert.ok(readFileSync(one).equals(readFileSync(eight)), `${extra.join(" ")}: 1 and 8 threads`);
      }
      // The cache keeps the backends apart for wasm32 too.
      assert.ok(!readFileSync(fast).equals(readFileSync(llvm)), "the fast module is not the LLVM artifact");
      assert.ok(!readFileSync(autoWasm).equals(readFileSync(llvm)), "default -O0 wasm32 uses the fast backend");
      assert.ok(readFileSync(output(undefined, "auto-again")).equals(readFileSync(autoWasm)), "a second default -O0 wasm32 build");
      assert.ok(readFileSync(output("fast", "fast-again")).equals(readFileSync(fast)), "a second fast build");
      assert.ok(readFileSync(output("llvm", "llvm-again")).equals(readFileSync(llvm)), "a second --backend llvm build");
    });

    step("the wasm32 comparison tells a module that does not finish from a slow one (G56)", () => {
      // The rule for an export that a module does not finish, on times that no machine has to reproduce.
      const limits = { ...WASM_LIMITS, long: 30_000, ratio: 6 };
      const cut = { timeout: true };
      assert.equal(wasmCutOff({ ms: 6_000 }, { ms: 29_000 }, limits), undefined, "two modules that finish are compared by their results");
      assert.equal(wasmCutOff({ ms: 900 }, cut, limits).differ, "fast does not finish within 30000 ms, llvm finished in 900 ms");
      assert.equal(wasmCutOff(cut, { ms: 5_000 }, limits).differ, "llvm does not finish within 30000 ms, fast finished in 5000 ms");
      assert.match(wasmCutOff({ ms: 5_001 }, cut, limits).undecided, /^fast does not finish within 30000 ms and llvm needed 5001 ms/);
      assert.equal(wasmCutOff(cut, cut, limits).undecided, "neither module finishes within 30000 ms");
      assert.equal(wasmCutOff(cut, {}, limits).differ, "llvm does not finish within 30000 ms, fast could not call the export");

      // The same on modules whose export returns at once, never returns, or never returns for a negative argument
      // (the shape of the exports of tests/fixtures that count down from their argument); `1` makes the result differ.
      const probe = (label, ...shape) => {
        const file = join(work, `probe-${label}.wasm`);
        writeFileSync(file, wasmProbe(...shape));
        return file;
      };
      const [quick, other, hang] = [probe("quick", "never"), probe("other", "never", 1), probe("hang", "always")];
      const [negative, negativeOther] = [probe("negative", "negative"), probe("negative-other", "negative", 1)];
      const negativeWrites = probe("negative-writes", "negative", 0, 2);
      const agree = { undecided: [], slow: [], stub: false };
      const values = /^tz_probe: llvm \{"attempts":.* fast \{"attempts":/;
      assert.deepEqual(wasmCompare(quick, quick), agree);
      assert.match(wasmCompare(quick, other).differ, values);
      // With a first wait that no worker meets, both exports go to the long run and are compared by their results
      // there: two cut-off exports used to count as agreement.
      const noFirst = { first: 0, long: 20_000, ratio: 6 };
      assert.deepEqual(wasmCompare(quick, quick, noFirst), agree);
      assert.match(wasmCompare(quick, other, noFirst).differ, values);
      const short = { first: 200, long: 3_000, ratio: 6 };
      assert.match(wasmCompare(quick, hang, short).differ, /^tz_probe: fast does not finish within 3000 ms, llvm finished in \d+ ms$/);
      assert.match(wasmCompare(hang, quick, short).differ, /^tz_probe: llvm does not finish within 3000 ms, fast finished in \d+ ms$/);
      const neither = { ...agree, undecided: ["tz_probe: neither module finishes within 3000 ms"] };
      assert.deepEqual(wasmCompare(hang, hang, short), neither);
      assert.deepEqual(wasmCompare(negative, negative, short), neither);
      // The attempts that ended before the one that does not are still compared, by result and by what they wrote:
      // the fifth is the number 0.
      const fifth = (outcome, wrote) => JSON.stringify({ outcome, wrote, stub: false });
      assert.equal(wasmCompare(negative, negativeOther, short).differ, `tz_probe: attempt 5: llvm ${fifth("0", ["write 1 "])} fast ${fifth("1", ["write 1 "])}`);
      assert.equal(wasmCompare(negative, negativeWrites, short).differ, `tz_probe: attempt 5: llvm ${fifth("0", ["write 1 "])} fast ${fifth("0", ["write 1 \u0000\u0000"])}`);
      // A module that is cut off does not say whether the call it was in reached a stubbed import: with a ratio
      // that leaves every cut-off undecided, an export that ended beside one that did not is no difference for that.
      const [stubbed, stubbedNegative] = [probe("stubbed", "never", 0, 0, "env"), probe("stubbed-negative", "negative", 0, 0, "env")];
      assert.deepEqual(wasmCompare(stubbed, stubbed), { ...agree, stub: true });
      const beside = wasmCompare(stubbed, stubbedNegative, { ...short, ratio: Infinity });
      assert.equal(beside.differ, undefined);
      assert.match(beside.undecided[0], /^tz_probe: fast does not finish within 3000 ms and llvm needed \d+ ms/);
      assert.equal(beside.stub, true);
      assert.match(wasmCompare(stubbed, probe("stubbed-other", "never", 0, 0, "tsuzuri_io")).differ, /^tz_probe: llvm /);
    });

    step("a wasm32 object and the Clang object that does 128-bit arithmetic agree on the compiler runtime", () => {
      // Clang returns a 128-bit integer through a pointer, and the weak routines (`__multi3`, ...) that an object of
      // the fast backend defines must have the signatures of the calls in Clang's objects.
      const clang = process.env.TSUZURI_CLANG ?? "clang";
      const linker = process.env.TSUZURI_WASM_LD ?? "wasm-ld";
      const source = join(work, "int128.c");
      writeFileSync(source, [
        "typedef unsigned __int128 u128; typedef __int128 i128;",
        "void mul128(const u128 *a, const u128 *b, u128 *r) { *r = *a * *b; }",
        "void shl128(const u128 *a, int n, u128 *r) { *r = *a << n; }",
        "void udiv128(const u128 *a, const u128 *b, u128 *r) { *r = *a / *b; }",
        "void sdiv128(const i128 *a, const i128 *b, i128 *r) { *r = *a / *b; }",
        "",
      ].join("\n"));
      const run = (program, args) => {
        const result = spawnSync(program, args, { encoding: "utf8" });
        assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stderr}`);
        return result;
      };
      const user = join(work, "int128.o");
      run(clang, ["--target=wasm32-unknown-unknown", "-mbulk-memory", "-mno-simd128", "-O0", "-c", source, "-o", user]);
      const object = join(work, "hello-for-int128.o");
      cli(["build", hello, "--target", "wasm32", "-O0", "--backend", "fast", "--emit", "object", "-o", object]);
      const module = join(work, "int128.wasm");
      const linked = run(linker, ["--no-entry", "--allow-undefined", "--export-all", object, user, "-o", module]);
      assert.equal(linked.stderr, "", "wasm-ld warns about the routines of the compiler runtime");
      // Clang's code calls the routines of the object, so what it computes shows that they take its signatures.
      const compiled = new WebAssembly.Module(readFileSync(module));
      const env = {};
      for (const entry of WebAssembly.Module.imports(compiled)) {
        assert.equal(entry.kind, "function", `${entry.module}.${entry.name}`);
        (env[entry.module] ??= {})[entry.name] = () => 0;
      }
      const { exports } = new WebAssembly.Instance(compiled, env);
      const [a, b, r] = [4096, 4112, 4128];
      const view = () => new DataView(exports.memory.buffer);
      const store = (at, value) => {
        view().setBigUint64(at, BigInt.asUintN(64, value), true);
        view().setBigUint64(at + 8, BigInt.asUintN(64, value >> 64n), true);
      };
      const load = () => view().getBigUint64(r, true) | (view().getBigUint64(r + 8, true) << 64n);
      const wrap = (value) => BigInt.asUintN(128, value);
      for (const [x, y] of [[3n, 5n], [0xffffffffffffffffn, 0x10000000000n], [(1n << 100n) + 12345n, 977n], [(1n << 127n) + 7n, 3n]]) {
        store(a, x);
        store(b, y);
        exports.mul128(a, b, r);
        assert.equal(load(), wrap(x * y), `${x} * ${y}`);
        exports.udiv128(a, b, r);
        assert.equal(load(), x / y, `${x} / ${y} unsigned`);
        exports.sdiv128(a, b, r);
        assert.equal(load(), wrap(BigInt.asIntN(128, x) / BigInt.asIntN(128, y)), `${x} / ${y} signed`);
        for (const n of [0, 1, 63, 64, 100]) {
          exports.shl128(a, n, r);
          assert.equal(load(), wrap(x << BigInt(n)), `${x} << ${n}`);
        }
      }
    });

    step("tsuzuri test reports the same on both backends", () => {
      for (const fixture of ["property", "coverage"]) {
        const directory = join(root, "tests", "fixtures", fixture);
        const run = (backend) => observe(execute(compiler, ["test", directory, "-O0", "--backend", backend]));
        const expected = run("llvm");
        assert.match(expected.stdout, /^(not )?ok 1 - /m, fixture);
        assert.deepEqual(run("fast"), expected, fixture);
      }
      const directory = join(root, "tests", "fixtures", "coverage");
      const lcov = (backend) => {
        const file = join(work, `coverage-${backend}.lcov`);
        execute(compiler, ["test", directory, "-O0", "--backend", backend, "--coverage", file]);
        return readFileSync(file);
      };
      assert.ok(lcov("llvm").equals(lcov("fast")), "the coverage report depends on the backend");
    });

    step("tsuzuri test --index N -g builds the runner of a test with half arithmetic, as the ordinary runner is", () => {
      // The runner for a debugger took the hardware half of an AArch64 machine for its IR, which the fast backend does not
      // translate (E2002), where the runner of `test` used the integer routines of the runtime.
      const project = join(work, "half-test");
      mkdirSync(project, { recursive: true });
      writeFileSync(join(project, "Main.tz"), [
        "def half_add :: f32 -> f32 -> f32",
        "fn half_add x y = ((x as f16) + (y as f16)) as f32",
        "",
        'test "half sum" = Test.is_true (half_add 1.5 2.25 == 3.75)',
        'test "half fails" = Test.is_true (half_add 1.5 2.25 == 3.0)',
        "",
      ].join("\n"));
      const ordinary = (backend) => observe(execute(compiler, ["test", project, "--backend", backend]));
      const [fastTests, llvmTests] = [ordinary("fast"), ordinary("llvm")];
      assert.match(fastTests.stdout, /^ok 1 - Main half sum$/m);
      assert.match(fastTests.stdout, /^not ok 2 - Main half fails$/m);
      assert.deepEqual(fastTests, llvmTests);
      if (windows) {
        rejects(["test", project, "--backend", "fast", "--index", "0", "-g", "-o", join(work, `half-fast-0${executable}`)], "--backend fast does not support -g on Windows");
      } else {
        // The runner of one test, which a debugger starts: it runs the test as `test` does.
        const runner = (backend, index) => {
          const output = join(work, `half-${backend}-${index}`);
          const built = cli(["test", project, "--backend", backend, "--index", String(index), "-g", "-o", output, "--json"]);
          const { program, arguments: runnerArguments } = JSON.parse(built.stdout.trim().split("\n").pop());
          return observe(execute(program, runnerArguments));
        };
        const passes = runner("fast", 0);
        assert.equal(passes.status, 0, `${passes.signal} ${passes.stderr}`);
        assert.deepEqual(passes, runner("llvm", 0));
        const fails = runner("fast", 1);
        assert.ok(fails.status !== 0, "a failing test ends the runner with a failure");
        assert.deepEqual(fails, runner("llvm", 1));
      }
    });

    step("-g gives the functions of the fast backend the lines of the LLVM backend", () => {
      if (windows) {
        rejects(["build", hello, "-O0", "-g", "--backend", "fast", "-o", join(work, `debug-fast${executable}`)], "--backend fast does not support -g on Windows");
      } else {
        const tool = dwarfdumpTool();
        for (const project of [hello, functional]) {
          const llvm = join(work, "debug-llvm");
          const fast = join(work, "debug-fast");
          cli(["build", project, "-O0", "-g", "-o", llvm]);
          cli(["build", project, "-O0", "-g", "--backend", "fast", "-o", fast]);
          assert.deepEqual(observe(execute(fast, [], { cwd: project })), observe(execute(llvm, [], { cwd: project })));
          if (!tool) continue;
          const verified = execute(tool, ["--verify", debugFile(fast)]);
          assert.match(verified.stdout, /No errors\./, verified.stdout + verified.stderr);
          const expected = linesByFunction(tool, debugFile(llvm));
          const actual = linesByFunction(tool, debugFile(fast));
          assert.ok(actual.has("Main.main"), "the fast build has no Main.main");
          for (const [name, lines] of expected) {
            // Only what an entry or an export reaches is translated.
            if (!actual.has(name)) continue;
            for (const line of lines) assert.ok(actual.get(name).has(line), `${name} lacks ${line}`);
          }
        }
      }
      // A build without -g has no debug sections at all.
      const plain = join(work, "plain.o");
      cli(["build", windows ? pureLib : hello, "-O0", "--backend", "fast", "--emit", "object", "-o", plain]);
      assert.ok(!readFileSync(plain).includes("debug_line"), "an object without -g has a line table");
    });

    step("without the flag the LLVM output is unchanged", () => {
      for (const level of ["-O0", "-O3"]) {
        const plain = join(work, `plain${level}.ll`);
        const explicit = join(work, `explicit${level}.ll`);
        cli(["build", hello, level, "--emit", "llvm", "--no-cache", "-o", plain]);
        cli(["build", hello, level, "--emit", "llvm", "--backend", "llvm", "--no-cache", "-o", explicit]);
        assert.ok(readFileSync(plain).equals(readFileSync(explicit)), level);
        if (process.env.TSUZURI_BASELINE) {
          const baseline = join(work, `baseline${level}.ll`);
          const result = spawnSync(process.env.TSUZURI_BASELINE, ["build", hello, level, "--emit", "llvm", "--no-cache", "-o", baseline], { encoding: "utf8" });
          assert.equal(result.status, 0, result.stderr);
          assert.ok(readFileSync(plain).equals(readFileSync(baseline)), `${level} differs from TSUZURI_BASELINE`);
        }
      }
    });
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

// ---- every project of examples/ and tests/fixtures/ ----

function projects() {
  const found = [];
  for (const [kind, parent] of [["examples", "examples"], ["fixtures", join("tests", "fixtures")]]) {
    for (const name of readdirSync(join(root, parent)).sort()) {
      const directory = join(root, parent, name);
      if (statSync(directory).isDirectory()) found.push({ name: `${kind}/${name}`, directory });
    }
  }
  return found;
}

// W36: an `extern def` that passes or returns a `@c_layout` record by value lowers to an aggregate, a vector, `byval`
// or `sret` wherever the record is not one integer or float, and the translator refuses those forms by design
// (docs/language.md, 構造体の値渡しと値返し: `--backend llvm` builds them). The projects below hold such externs. Their
// fast build must either succeed like any other project or be E2002 for exactly this reason; any other failure, and
// this failure in any other project, is still a difference.
const BY_VALUE_RECORDS = new Set(["fixtures/c_layout", "fixtures/c_layout_by_value", "fixtures/com_objects"]);
const BY_VALUE_REFUSAL = /the fast backend cannot (?:translate (?:the (?:result|parameter) type .+ of an external function|a (?:byval or sret (?:argument of a call|parameter) of an external function|call through a pointer with a byval or sret argument)|Domain\.run or trap-return recovery on Windows ARM64)|merge the Windows trap\/domain C runtime into a single COFF object)/;
const refusedByValue = (name, stderr) =>
  (BY_VALUE_RECORDS.has(name)
    || (windows && stderr.includes("merge the Windows trap/domain C runtime"))
    || (windows && process.arch === "arm64" && stderr.includes("Domain.run or trap-return recovery on Windows ARM64")))
  && BY_VALUE_REFUSAL.test(stderr.trim().split("\n")[0]);

function programs(compilerArgument) {
  const { compiler, work, execute } = session(compilerArgument);
  // FAST_DEBUG=1 builds every project with -g, so that the line tables are made and the programs still agree.
  const debug = process.env.FAST_DEBUG ? ["-g"] : [];
  // The software half-precision helpers are exported by an object that uses `f16` under the soft
  // path, which the fast backend always takes; the LLVM backend takes it only where the host has no
  // half-precision hardware.
  const exported = (object) => execute(nmTool, [...nmArgs, object]).stdout.split(/\r?\n/)
    .map((line) => line.trim().split(/\s+/).at(-1))
    .filter((name) => name && !isInternalCoffPool(name) && !/^_?tsuzuri_(?:soft_|bid|fix|rat)/.test(name))
    .sort();
  let same = 0;
  let libraries = 0;
  const differ = [];
  const skipped = [];
  const refused = [];
  try {
    for (const { name, directory } of projects()) {
      const label = name.replace("/", "-");
      const llvm = join(work, `${label}.llvm${executable}`);
      const fast = join(work, `${label}.fast${executable}`);
      const reference = execute(compiler, ["build", directory, "-O0", "--backend", "llvm", ...debug, "-o", llvm]);
      if (reference.status !== 0) {
        // A library has no entry point: what its object exports must be the same.
        const object = join(work, `${label}.llvm.o`);
        if (!/E2004/.test(reference.stderr) || execute(compiler, ["build", directory, "-O0", "--backend", "llvm", ...debug, "--emit", "object", "-o", object]).status !== 0) {
          skipped.push(`${name}: the LLVM build fails`);
          continue;
        }
        const built = execute(compiler, ["build", directory, "-O0", ...debug, "--backend", "fast", "--emit", "object", "-o", join(work, `${label}.fast.o`)]);
        if (built.status !== 0 && refusedByValue(name, built.stderr)) {
          refused.push(name);
        } else if (built.status !== 0) {
          differ.push(`${name}: BUILD ${built.stderr.trim().split("\n")[0].slice(0, 300)}`);
        } else if (exported(object).join(" ") !== exported(join(work, `${label}.fast.o`)).join(" ")) {
          differ.push(`${name}: the exported symbols differ`);
        } else {
          libraries++;
        }
        continue;
      }
      const built = execute(compiler, ["build", directory, "-O0", ...debug, "--backend", "fast", "-o", fast]);
      if (built.status !== 0 && refusedByValue(name, built.stderr)) {
        refused.push(name);
        continue;
      }
      if (built.status !== 0) {
        differ.push(`${name}: BUILD ${built.stderr.trim().split("\n")[0].slice(0, 300)}`);
        continue;
      }
      const expected = execute(llvm, [], { cwd: directory, timeout: 20_000 });
      if (expected.error) {
        skipped.push(`${name}: the program does not end within 20 s`);
        continue;
      }
      const actual = execute(fast, [], { cwd: directory, timeout: 20_000 });
      try {
        assert.deepEqual(observe(actual), observe(expected));
        same++;
      } catch {
        differ.push(`${name}: llvm status ${expected.status ?? expected.signal}, fast status ${actual.status ?? actual.signal}`);
      }
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  console.log(`same-output=${same} same-exports=${libraries} differ=${differ.length} skipped=${skipped.length} refused-by-value=${refused.length}`);
  for (const line of differ) console.log(`DIFFER ${line}`);
  for (const line of skipped) console.log(`skipped ${line}`);
  for (const line of refused) console.log(`refused ${line}: a record by value in an extern function (E2002, as specified)`);
  process.exit(differ.length === 0 ? 0 : 1);
}

// ---- what the translator rejects ----

function inventory(compilerArgument) {
  const { compiler, work, execute } = session(compilerArgument);
  const debug = process.env.FAST_DEBUG ? ["-g"] : [];
  const translator = binary("tz-fast-cc", "TSUZURI_FAST_CC");
  let translated = 0;
  const reasons = new Map();
  const noIr = [];
  try {
    for (const { name, directory } of projects()) {
      const label = name.replace("/", "-");
      const ir = join(work, `${label}.ll`);
      if (execute(compiler, ["build", directory, "--emit", "llvm", "-O0", ...debug, "-o", ir]).status !== 0) {
        noIr.push(name);
        continue;
      }
      const result = execute(translator, [ir, "-o", join(work, `${label}.o`)]);
      if (result.status === 0) {
        translated++;
        continue;
      }
      const reason = result.stderr.trim().split("\n")[0].slice(0, 200);
      reasons.set(reason, [...(reasons.get(reason) ?? []), name]);
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  const rejected = [...reasons.values()].reduce((sum, names) => sum + names.length, 0);
  console.log(`translated=${translated} rejected=${rejected} without-ir=${noIr.length}`);
  for (const [reason, names] of reasons) console.log(`  x${names.length} ${reason}\n    ${names.join(" ")}`);
  // The LLVM IR of a host with the hardware half-precision path has `half`, which the driver
  // replaces by the software path whenever it translates, and the records by value of W36 are
  // refused by design in the projects that hold them; every other rejection is a gap.
  const gaps = [...reasons].filter(([reason, names]) =>
    !/\bhalf\b/.test(reason) && !names.every((name) => refusedByValue(name, reason)));
  process.exit(gaps.length === 0 ? 0 : 1);
}

// ---- line tables (-g) ----

// llvm-dwarfdump: TSUZURI_DWARFDUMP, the PATH, the Xcode tools or Homebrew's LLVM.
function dwarfdumpTool() {
  const candidates = [process.env.TSUZURI_DWARFDUMP, "llvm-dwarfdump", "/Library/Developer/CommandLineTools/usr/bin/llvm-dwarfdump",
    "/opt/homebrew/opt/llvm/bin/llvm-dwarfdump", "/opt/homebrew/opt/llvm@21/bin/llvm-dwarfdump", "/usr/local/opt/llvm/bin/llvm-dwarfdump"];
  return candidates.find((tool) => tool && spawnSync(tool, ["--version"], { stdio: "ignore" }).status === 0);
}

// The file that holds the DWARF of a `-g` build: macOS keeps it beside the executable, in a flat dSYM.
const debugFile = (output) => (process.platform === "darwin" ? `${output}.dwarf` : output);

// The source lines of every function in a debug file, as { function name -> Set of "file:line" }, with the
// rows and the subprograms read from llvm-dwarfdump's text. Line 0 is "no line" and an end of sequence is no code.
function linesByFunction(tool, file) {
  const run = (flag) => {
    const result = spawnSync(tool, [flag, file], { encoding: "utf8", maxBuffer: 1 << 28 });
    assert.equal(result.status, 0, `${tool} ${flag} ${file}\n${result.stderr}`);
    return result.stdout;
  };
  const functions = [];
  let current;
  for (const line of run("--debug-info").split("\n")) {
    if (/DW_TAG_/.test(line)) {
      if (current?.name !== undefined && current.low !== undefined) functions.push(current);
      current = /DW_TAG_subprogram/.test(line) ? {} : undefined;
      continue;
    }
    if (!current) continue;
    let found;
    if ((found = /DW_AT_name\s+\("(.*)"\)/.exec(line))) current.name = found[1];
    else if ((found = /DW_AT_low_pc\s+\(0x([0-9a-f]+)\)/.exec(line))) current.low = BigInt(`0x${found[1]}`);
    else if ((found = /DW_AT_high_pc\s+\(0x([0-9a-f]+)\)/.exec(line))) current.high = BigInt(`0x${found[1]}`);
  }
  if (current?.name !== undefined && current.low !== undefined) functions.push(current);
  const directories = new Map();
  const files = new Map();
  const rows = [];
  let lastFile;
  for (const line of run("--debug-line").split("\n")) {
    let found;
    if (/^debug_line\[/.test(line)) {
      directories.clear();
      files.clear();
    } else if ((found = /include_directories\[\s*(\d+)\]\s*=\s*"(.*)"/.exec(line))) directories.set(Number(found[1]), found[2]);
    else if ((found = /file_names\[\s*(\d+)\]:/.exec(line))) lastFile = Number(found[1]);
    else if ((found = /^\s+name:\s+"(.*)"/.exec(line))) files.set(lastFile, { name: found[1] });
    else if ((found = /^\s+dir_index:\s+(\d+)/.exec(line))) files.get(lastFile).directory = Number(found[1]);
    else if ((found = /^0x([0-9a-f]+)\s+(\d+)\s+\d+\s+(\d+)\s+\d+\s+\d+\s+\d+\s*(.*)$/.exec(line))) {
      const file = files.get(Number(found[3]));
      const directory = file && file.directory ? `${directories.get(file.directory)}/` : "";
      rows.push({ address: BigInt(`0x${found[1]}`), line: Number(found[2]), file: file ? directory + file.name : "?", end: /end_sequence/.test(found[4]) });
    }
  }
  const table = new Map();
  for (const { name, low, high } of functions) {
    const lines = table.get(name) ?? new Set();
    for (const row of rows) {
      if (row.end || row.line === 0 || row.address < low || row.address >= (high < low ? low + high : high)) continue;
      lines.add(`${row.file}:${row.line}`);
    }
    table.set(name, lines);
  }
  return table;
}

// `-g` builds of every project with both backends: llvm-dwarfdump accepts the debug file of the fast one, and its
// functions have the lines that the LLVM backend's have.
function debugLines(compilerArgument) {
  const { compiler, work, execute } = session(compilerArgument);
  const tool = dwarfdumpTool();
  if (!tool) {
    console.log("skipped: llvm-dwarfdump is not available (set TSUZURI_DWARFDUMP)");
    return;
  }
  let projectsChecked = 0;
  let functionsChecked = 0;
  let identical = 0;
  let extras = 0;
  let unreached = 0;
  const problems = [];
  const different = [];
  try {
    for (const { name, directory } of projects()) {
      const label = name.replace("/", "-");
      const llvm = join(work, `${label}.llvm`);
      const fast = join(work, `${label}.fast`);
      const reference = execute(compiler, ["build", directory, "-O0", "-g", "-o", llvm]);
      if (reference.status !== 0) continue;
      const built = execute(compiler, ["build", directory, "-O0", "-g", "--backend", "fast", "-o", fast]);
      if (built.status !== 0) {
        problems.push(`${name}: BUILD ${built.stderr.trim().split("\n")[0].slice(0, 300)}`);
        continue;
      }
      const verified = execute(tool, ["--verify", debugFile(fast)]);
      if (verified.status !== 0 || !/No errors\./.test(verified.stdout)) {
        problems.push(`${name}: llvm-dwarfdump --verify: ${(verified.stdout + verified.stderr).trim().split("\n").slice(-3).join(" | ").slice(0, 300)}`);
        continue;
      }
      projectsChecked++;
      const expected = linesByFunction(tool, debugFile(llvm));
      const actual = linesByFunction(tool, debugFile(fast));
      for (const [functionName, lines] of expected) {
        // The fast backend translates only what an entry or an export reaches; the LLVM backend's -O0 object keeps
        // the other functions too.
        if (!actual.has(functionName)) {
          unreached++;
          continue;
        }
        functionsChecked++;
        const got = actual.get(functionName);
        const missing = [...lines].filter((line) => !got.has(line));
        const extra = [...got].filter((line) => !lines.has(line));
        // A line that only the fast backend has comes from code that Clang's FastISel folds into its user, such as the
        // address of a constant.
        if (extra.length > 0) extras++;
        if (missing.length === 0) identical++;
        else different.push(`${name}: ${functionName} missing ${missing.slice(0, 4).join(",")}`);
      }
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  console.log(`projects=${projectsChecked} functions=${functionsChecked} with-every-line=${identical} missing-lines=${different.length} with-extra-lines=${extras} unreached=${unreached} problems=${problems.length}`);
  for (const line of problems) console.log(`PROBLEM ${line}`);
  for (const line of different.slice(0, 40)) console.log(`MISSING ${line}`);
  process.exit(problems.length === 0 && different.length === 0 ? 0 : 1);
}

// ---- WebAssembly (wasm32) ----

// The body of a worker: a fresh instance of the module with a host that records what the program writes, then
// every attempt at calling one export, each reported as it ends with what it wrote. A hung export is cut off by
// the parent, not here.
function wasmWorker() {
  const { workerData, parentPort } = require("node:worker_threads");
  const { readFileSync } = require("node:fs");
  const module = new WebAssembly.Module(readFileSync(workerData.file));
  const log = [];
  let memory;
  let stub = false;
  const imports = {};
  for (const { module: from, name, kind } of WebAssembly.Module.imports(module)) {
    imports[from] ??= {};
    if (kind !== "function") continue;
    imports[from][name] = from === "tsuzuri_io" && name === "write"
      ? (fd, pointer, length) => {
        log.push(`write ${fd} ${Buffer.from(memory.buffer, pointer, Number(length)).toString("latin1")}`);
        return 0;
      }
      : () => {
        stub = true;
        return 0;
      };
  }
  const outcome = (call) => {
    try {
      const value = call();
      return typeof value === "bigint" ? `${value}n` : String(value);
    } catch (error) {
      const text = `${error.constructor.name}: ${String(error.message).split("\n")[0]}`;
      // A runaway recursion ends in whichever limit comes first: V8's stack, whose frames are larger in the fast
      // backend's code, or the shadow stack, which a wasm-ld layout puts at the bottom of the memory.
      return /Maximum call stack size exceeded|memory access out of bounds/.test(text) ? "stack exhausted" : text;
    }
  };
  let instance;
  try {
    instance = new WebAssembly.Instance(module, imports);
  } catch (error) {
    parentPort.postMessage({ instantiate: String(error.message).split("\n")[0] });
    return;
  }
  memory = instance.exports.memory;
  const value = instance.exports[workerData.name];
  // The parameter types are not visible from JavaScript: try BigInts, then numbers, with the same inputs for both modules.
  const attempts = [];
  const started = performance.now();
  for (const make of [(n) => BigInt(n), (n) => n]) {
    for (const seed of [0, 1, 7, -3]) {
      const [written, stubbed] = [log.length, stub];
      stub = false;
      attempts.push(outcome(() => value(...Array.from({ length: value.length }, (_, index) => make(seed + index)))));
      parentPort.postMessage({ call: { outcome: attempts.at(-1), wrote: log.slice(written), stub } });
      stub ||= stubbed;
    }
  }
  parentPort.postMessage({ attempts, log, stub, ms: Math.round(performance.now() - started) });
}

// G56: the waits for one export, in milliseconds. All the attempts at an export run in one worker. `first` is the
// wait of the first pass, where the two modules run one after the other. An export that either module does not
// finish within it runs again with `long` in both modules at the same time, so that the two are compared by what
// they return and not by which of them a slow machine cuts off. When one module does not finish within `long`
// either, that is a difference only if the other needed at most `long / ratio`, the 5 seconds within which this
// check has always called a module that does not answer different: nearer to the limit, and when neither
// finishes, the export is undecided, which is not agreement. `first` only chooses what runs again. Measured on
// tests/fixtures (2026-12-04, G56): one export needs about 5 to 11 seconds (a 2^32-step loop), fifteen never end
// for a negative i64 argument, the rest take about a second or less, and the slower module of an export took at
// most 4.2 times as long as the other. Every export that never ends costs `long` once in each run of the suite.
const WASM_LIMITS = { first: 2_000, long: 30_000, ratio: 6 };

// One export of a module in a fresh worker: what the worker reported at the end, or `{ timeout: true }` when it does
// not report within `limit` milliseconds, and in both cases `calls`, the attempts that had ended by then.
async function wasmCall(file, name, limit) {
  const worker = new Worker(`(${wasmWorker})()`, { eval: true, workerData: { file, name } });
  const calls = [];
  const result = await new Promise((done) => {
    const timer = setTimeout(() => done({ timeout: true, calls: [...calls] }), limit);
    worker.on("message", (message) => {
      if ("call" in message) {
        calls.push(message.call);
        return;
      }
      clearTimeout(timer);
      done({ ...message, calls });
    });
    worker.once("error", (error) => {
      clearTimeout(timer);
      done({ error: String(error.message).split("\n")[0] });
    });
  });
  await worker.terminate();
  return result;
}

// What `wasmCall` reported, split into what the two backends' modules must agree on, and what is compared in
// another way: `calls` repeats the result of an export that ended, and is all there is of one that did not.
const wasmSplit = ({ stub, ms, calls = [], ...result }) => ({ result, stub: Boolean(stub), ms, calls });

// `node tests/fast_backend.mjs __wasmrun FILE.wasm [LIMIT]`: calls every exported function (the entry first, the
// rest by name) in a fresh instance with a few inputs, and prints what happened as JSON: `results` and `stub`,
// which the two backends' modules must agree on, and for each export that ended within LIMIT its time (`ms`) and
// whether it reached a stubbed host import (`stubbed`).
async function wasmRun(file, limit = WASM_LIMITS.first) {
  const module = new WebAssembly.Module(readFileSync(file));
  const names = WebAssembly.Module.exports(module)
    .filter(({ kind, name }) => kind === "function" && !/^(tsuzuri_(alloc|free|thread|async)|__)/.test(name))
    .map(({ name }) => name).sort()
    .sort((a, b) => Number(b === "tsuzuri_main") - Number(a === "tsuzuri_main"));
  const results = {};
  const ms = {};
  const stubbed = {};
  let stub = false;
  for (const name of names) {
    const call = wasmSplit(await wasmCall(file, name, limit));
    results[name] = call.result;
    stub ||= call.stub;
    if (call.ms !== undefined) [ms[name], stubbed[name]] = [call.ms, call.stub];
  }
  console.log(JSON.stringify({ results, stub, ms, stubbed }));
}

// `node tests/fast_backend.mjs __wasmpair LLVM.wasm FAST.wasm EXPORT LIMIT`: one export in the two modules at the
// same time, each as `wasmCall` reports it.
async function wasmPair(llvm, fast, name, limit) {
  const [a, b] = await Promise.all([wasmCall(llvm, name, limit), wasmCall(fast, name, limit)]);
  console.log(JSON.stringify({ llvm: a, fast: b }));
}

// What a run of `__wasmrun` shows without the times, which differ from run to run.
const wasmBehavior = ({ results, stub }) => JSON.stringify({ results, stub });

// The parsed output of `__wasmrun` for a module, or `{ failure }` when the run printed nothing.
function wasmDescribe(file, limit = WASM_LIMITS.first) {
  const result = spawnSync(process.execPath, [self, "__wasmrun", file, String(limit)], { encoding: "utf8", timeout: 120_000, maxBuffer: 1 << 26 });
  return result.status === 0 && result.stdout
    ? JSON.parse(result.stdout)
    : { failure: `run failed: ${result.error?.code ?? result.status} ${result.stderr.trim().split("\n")[0]}` };
}

// G56: what to make of an export after the long run, from whether each module was cut off and how long the one
// that ended took (no time: it could not call the export at all). `undefined` when both ended: their results are
// compared like those of any export.
function wasmCutOff(llvm, fast, { long, ratio }) {
  if (!llvm.timeout && !fast.timeout) return undefined;
  if (llvm.timeout && fast.timeout) return { undecided: `neither module finishes within ${long} ms` };
  const [cut, ended, ms] = llvm.timeout ? ["llvm", "fast", fast.ms] : ["fast", "llvm", llvm.ms];
  if (ms === undefined) return { differ: `${cut} does not finish within ${long} ms, ${ended} could not call the export` };
  return ms * ratio <= long
    ? { differ: `${cut} does not finish within ${long} ms, ${ended} finished in ${ms} ms` }
    : { undecided: `${cut} does not finish within ${long} ms and ${ended} needed ${ms} ms, too near the limit to tell a hang from a slower module` };
}

// G56: compares what two modules with the same exports do. `{ differ }` holds the first difference. Otherwise
// `undecided` lists the exports that at least one module did not finish, `slow` those that took over a second in
// either module, and `stub` says whether a host import was stubbed. Whether an export reached a stubbed import is
// compared like its result: for an export that both modules ended, and call by call for one that was cut off,
// since a module that is cut off does not say what the call it was in had reached.
function wasmCompare(llvmFile, fastFile, limits = WASM_LIMITS) {
  const llvm = wasmDescribe(llvmFile, limits.first);
  const fast = wasmDescribe(fastFile, limits.first);
  if (llvm.failure || fast.failure) {
    return llvm.failure === fast.failure
      ? { undecided: [], slow: [], stub: false }
      : { differ: `llvm ${(llvm.failure ?? wasmBehavior(llvm)).slice(0, 120)} | fast ${(fast.failure ?? wasmBehavior(fast)).slice(0, 120)}` };
  }
  const undecided = [];
  const slow = [];
  let stub = false;
  for (const name of new Set([...Object.keys(llvm.results), ...Object.keys(fast.results)])) {
    let [a, b] = [llvm, fast].map((side) => ({ result: side.results[name], ms: side.ms[name], stub: Boolean(side.stubbed[name]) }));
    if (a.result?.timeout || b.result?.timeout) {
      const pair = spawnSync(process.execPath, [self, "__wasmpair", llvmFile, fastFile, name, String(limits.long)], {
        encoding: "utf8", timeout: limits.long + 60_000, maxBuffer: 1 << 26,
      });
      if (pair.status !== 0 || !pair.stdout) return { differ: `${name}: the long run failed: ${pair.error?.code ?? pair.status} ${pair.stderr.trim().split("\n")[0]}` };
      const again = JSON.parse(pair.stdout);
      [a, b] = [wasmSplit(again.llvm), wasmSplit(again.fast)];
    }
    stub ||= a.stub || b.stub;
    if (a.result?.timeout || b.result?.timeout) {
      // The attempts that both modules ended are compared, by result and by what they wrote, whatever happens to
      // the one that did not end.
      for (let index = 0; index < Math.min(a.calls.length, b.calls.length); index++) {
        const [expected, actual] = [JSON.stringify(a.calls[index]), JSON.stringify(b.calls[index])];
        if (expected !== actual) return { differ: `${name}: attempt ${index + 1}: llvm ${expected.slice(0, 200)} fast ${actual.slice(0, 200)}` };
      }
      const verdict = wasmCutOff({ timeout: a.result.timeout, ms: a.ms }, { timeout: b.result.timeout, ms: b.ms }, limits);
      if (verdict.differ) return { differ: `${name}: ${verdict.differ}` };
      undecided.push(`${name}: ${verdict.undecided}`);
      continue;
    }
    const [expected, actual] = [JSON.stringify(a.result), JSON.stringify(b.result)];
    if (expected !== actual) return { differ: `${name}: llvm ${String(expected).slice(0, 200)} fast ${String(actual).slice(0, 200)}` };
    if (a.stub !== b.stub) return { differ: `${name}: reached a stubbed host import: llvm ${a.stub} fast ${b.stub}` };
    if (Math.max(a.ms ?? 0, b.ms ?? 0) > 1_000) slow.push(`${name}: llvm ${a.ms} ms, fast ${b.ms} ms`);
  }
  return { undecided, slow, stub };
}

// G56: a module with the one export `tz_probe :: i32 -> i32` for the checks of the comparison itself. The export
// writes `length` bytes of its memory to the host, runs a loop that never ends when `hang` is "always", or
// "negative" and the argument is below zero, and returns its argument plus `bias`. With another `host` than
// `tsuzuri_io`, the write is an import that the worker stubs.
function wasmProbe(hang, bias = 0, length = 0, host = "tsuzuri_io") {
  assert.ok(bias >= 0 && bias < 64 && length >= 0 && length < 64, "the constants are one-byte LEB128");
  const spin = [0x03, 0x40, 0x0c, 0x00, 0x0b]; // loop: br 0
  const body = [
    0x00,
    0x41, 0x01, 0x41, 0x00, 0x41, length, 0x10, 0x00, 0x1a, // drop (write 1 0 length)
    ...{ never: [], always: spin, negative: [0x20, 0x00, 0x41, 0x00, 0x48, 0x04, 0x40, ...spin, 0x0b] }[hang], // if argument < 0
    0x20, 0x00, 0x41, bias, 0x6a, 0x0b,
  ];
  const section = (id, bytes) => [id, bytes.length, ...bytes];
  const name = (text) => [text.length, ...Buffer.from(text)];
  return Buffer.from([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...section(1, [0x02, 0x60, 0x03, 0x7f, 0x7f, 0x7f, 0x01, 0x7f, 0x60, 0x01, 0x7f, 0x01, 0x7f]),
    ...section(2, [0x01, ...name(host), ...name("write"), 0x00, 0x00]),
    ...section(3, [0x01, 0x01]),
    ...section(5, [0x01, 0x00, 0x01]),
    ...section(7, [0x02, ...name("memory"), 0x02, 0x00, ...name("tz_probe"), 0x00, 0x01]),
    ...section(10, [0x01, body.length, ...body]),
  ]);
}

function wasmPrograms(compilerArgument) {
  const { compiler, work, execute } = session(compilerArgument);
  const shape = (file) => spawnSync(process.execPath, ["-e", `
    const m = new WebAssembly.Module(require("fs").readFileSync(process.argv[1]));
    const key = (entry) => JSON.stringify(entry);
    console.log(JSON.stringify([WebAssembly.Module.imports(m).map(key).sort(), WebAssembly.Module.exports(m).map(key).sort()]));`, file], { encoding: "utf8" }).stdout.trim();
  const validate = (file) => spawnSync(process.execPath, ["-e", `process.exit(WebAssembly.validate(require("fs").readFileSync(process.argv[1])) ? 0 : 1)`, file]).status === 0;
  let same = 0;
  let stubbed = 0;
  const sizes = { llvm: 0, fast: 0 };
  const differ = [];
  const undecided = [];
  const slow = [];
  const skipped = [];
  const extra = process.env.FAST_WASM_ARGS ? process.env.FAST_WASM_ARGS.split(" ") : [];
  try {
    for (const { name, directory } of projects()) {
      const label = name.replace("/", "-");
      const llvm = join(work, `${label}.llvm.wasm`);
      const fast = join(work, `${label}.fast.wasm`);
      const reference = execute(compiler, ["build", directory, "--target", "wasm32", "-O0", ...extra, "-o", llvm]);
      if (reference.status !== 0) {
        skipped.push(`${name}: the LLVM build fails`);
        continue;
      }
      const built = execute(compiler, ["build", directory, "--target", "wasm32", "-O0", ...extra, "--backend", "fast", "-o", fast]);
      if (built.status !== 0) {
        differ.push(`${name}: BUILD ${built.stderr.trim().split("\n")[0].slice(0, 300)}`);
        continue;
      }
      if (!validate(fast)) {
        differ.push(`${name}: the module does not validate`);
        continue;
      }
      if (shape(llvm) !== shape(fast)) {
        differ.push(`${name}: the imports or exports differ`);
        continue;
      }
      const verdict = wasmCompare(llvm, fast);
      if (verdict.differ) {
        differ.push(`${name}: ${verdict.differ}`);
        continue;
      }
      slow.push(...verdict.slow.map((line) => `${name}: ${line}`));
      if (verdict.undecided.length > 0) {
        undecided.push(...verdict.undecided.map((line) => `${name}: ${line}`));
        continue;
      }
      same++;
      sizes.llvm += statSync(llvm).size;
      sizes.fast += statSync(fast).size;
      if (verdict.stub) stubbed++;
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  console.log(`same-behavior=${same} (with host imports stubbed: ${stubbed}) differ=${differ.length} undecided=${undecided.length} skipped=${skipped.length}`);
  console.log(`module bytes: llvm ${sizes.llvm}, fast ${sizes.fast} (${(sizes.fast / sizes.llvm).toFixed(2)}x)`);
  for (const line of differ) console.log(`DIFFER ${line}`);
  // Neither of these fails the run: how long an export takes depends on the machine (G56).
  for (const line of undecided) console.log(`UNDECIDED ${line}`);
  for (const line of slow) console.log(`slow ${line}`);
  for (const line of skipped) console.log(`skipped ${line}`);
  process.exit(differ.length === 0 ? 0 : 1);
}

const [mode, ...rest] = process.argv.slice(2);
switch (mode) {
  case "__clang": clangWrapper(rest); break;
  case "__tsuzuri": compilerWrapper(rest); break;
  case "__wasmrun": await wasmRun(rest[0], rest[1] === undefined ? undefined : Number(rest[1])); break;
  case "__wasmpair": await wasmPair(rest[0], rest[1], rest[2], Number(rest[3])); break;
  case "wrapper": console.log(writeWrappers(resolve(rest[0] ?? join(root, "target", "fast-wrapper")))); break;
  case "parity": parity(rest); break;
  case "programs": programs(rest[0]); break;
  case "wasm": wasmPrograms(rest[0]); break;
  case "inventory": inventory(rest[0]); break;
  case "debug": debugLines(rest[0]); break;
  case undefined: checks(); break;
  default: checks(mode);
}
