// PM08 / PM17 / PM22 / GA16: the size optimization levels, --strip, the integer runtime split (text, format specs,
// Parse), Mach-O __DATA elimination, and bundled distribution size checks.
//   node tests/size.mjs [path/to/tsuzuri] [--bundle]
// Sizes are deterministic, so the checks compare bytes exactly where a fixed relation is promised and say
// "not larger" where it is not; on darwin-arm64, PM17/PM22/GA16 also enforce the 35,000 B ceiling and __DATA
// layout of examples/hello (and bundled Mach-O executables under --bundle), while no speed threshold is checked.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { artifactFingerprint } from "../benchmarks/metrics.mjs";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
let compilerArg = null;
let bundleMode = false;
for (const arg of process.argv.slice(2)) {
  if (arg === "--bundle") {
    bundleMode = true;
  } else if (arg.startsWith("-")) {
    throw new Error(`unknown option '${arg}'\nusage: node tests/size.mjs [path/to/tsuzuri] [--bundle]`);
  } else if (compilerArg === null) {
    compilerArg = arg;
  } else {
    throw new Error(`unexpected argument '${arg}'\nusage: node tests/size.mjs [path/to/tsuzuri] [--bundle]`);
  }
}
const compiler = resolve(compilerArg ?? join(root, "target/release/tsuzuri"));
const scratch = join(root, "target/size-tests");
mkdirSync(scratch, { recursive: true });
const directory = mkdtempSync(join(scratch, "run-"));
const suffix = process.platform === "win32" ? ".exe" : "";
const env = { ...process.env, TSUZURI_CACHE_DIR: join(directory, "cache"), TMPDIR: directory, TMP: directory, TEMP: directory };
const example = (name) => join(root, "examples", name);

function tsuzuri(args, { environment = env, status = 0 } = {}) {
  const result = spawnSync(compiler, args, { env: environment, encoding: "utf8", timeout: 600000, maxBuffer: 64 * 1024 * 1024 });
  assert.ifError(result.error);
  assert.equal(result.status, status, `tsuzuri ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
function execute(file, args = []) {
  const result = spawnSync(file, args, { encoding: "utf8", timeout: 120000 });
  assert.ifError(result.error);
  return { status: result.status, stdout: result.stdout, stderr: result.stderr };
}
let counter = 0;
function build(project, args, extension = suffix, environment = env) {
  const output = join(directory, `a${counter++}${extension}`);
  tsuzuri(["build", project, ...args, "-o", output], { environment });
  return output;
}
const sections = [];
function section(name, body) {
  sections.push([name, body]);
}
const wasmInstance = (file) => {
  const module = new WebAssembly.Module(readFileSync(file));
  assert.deepEqual(WebAssembly.Module.imports(module), [], `${file} imports nothing`);
  return new WebAssembly.Instance(module).exports;
};

// PB15: a function that the compiler generated has a serial number in its name (`tz.fn.$lambda.12`,
// `tz.apply.Map.put.$mono.3.0`). The text without the definitions of those functions, and with every name that has
// a serial number written alike, is what two builds share when one of them merged the equal copies.
const serial = (name) => name.replaceAll('"', "").split(".").some((part) => /^\d+$/.test(part));
const withoutGenerated = (ir) => ir
  .replace(/^define [^\n@]*@("[^"\n]+"|[^\s("]+)\([^\n]*\n(?:(?!\})[^\n]*\n)*\}\n\n?/gm, (block, name) => (serial(name) ? "" : block))
  .replace(/@("[^"\n]+"|[A-Za-z$._][\w$.-]*)/g, (token, name) => (serial(name) ? "@generated" : token));

const LEVELS = ["-O3", "-Os", "-Oz"];
const PROJECTS = ["hello", "point", "tzroutines"];

section("-Os and -Oz executables and run print what -O3 prints", () => {
  for (const name of PROJECTS) {
    const expected = execute(build(example(name), ["-O3"]));
    assert.equal(expected.status, 0, expected.stderr);
    assert.ok(expected.stdout.length > 0);
    for (const level of ["-Os", "-Oz"]) {
      const actual = execute(build(example(name), [level]));
      assert.deepEqual(actual, expected, `${name} ${level} executable`);
    }
    // `run` instruments traps and links the runtime into the module: the other link path.
    const ran = tsuzuri(["run", example(name), "-Oz"]);
    assert.equal(ran.stdout, expected.stdout, `${name} run -Oz`);
  }
});

section("-O3, -Os, and -Oz emit the same LLVM IR but for the inline attribute of closure functions (the level selects the optimizer, not the program)", () => {
  const emit = (level) => {
    const output = join(directory, `ir${counter++}.ll`);
    tsuzuri(["build", example("point"), level, "--emit", "llvm", "-o", output]);
    return readFileSync(output, "utf8");
  };
  const reference = emit("-O3");
  // PM02: a native build forces known closures inline at -O1 to -O3 only (the next section).
  const plain = reference.replace(/^(define internal [^\n]*@tz\.(?:apply\.|fn\.\$lambda\.)[^\n]*?) alwaysinline/gm, "$1");
  assert.equal(emit("-Os"), plain);
  assert.equal(emit("-Oz"), plain);
  assert.ok(!/\boptsize\b|\bminsize\b/.test(reference), "no optsize or minsize attributes are emitted");
});

section("the level changes only the inline attribute of the closure functions of a native build (PM02)", () => {
  const emit = (level, extra = []) => {
    const output = join(directory, `ir${counter++}.ll`);
    tsuzuri(["build", example("hello"), level, ...extra, "--emit", "llvm", "-o", output]);
    return readFileSync(output, "utf8");
  };
  const closureDefine = /^define internal [^\n]*@tz\.(?:apply\.|fn\.\$lambda\.)[^\n]*$/gm;
  const forced = (ir) => (ir.match(closureDefine) ?? []).filter((line) => line.includes(" alwaysinline"));
  const speed = emit("-O3");
  assert.ok(forced(speed).length > 0, "-O3 forces the adapters of closures inline");
  for (const level of ["-O1", "-O2"]) assert.equal(emit(level), speed, `${level} emits what -O3 emits`);
  // -O0 and the size levels leave the inlining of closures to the compiler.
  const plain = speed.replace(closureDefine, (line) => line.replace(" alwaysinline", ""));
  for (const level of ["-Os", "-Oz"]) {
    const ir = emit(level);
    assert.equal(forced(ir).length, 0, `${level} leaves the inlining of closures to the compiler`);
    assert.equal(ir, plain, `${level}: nothing else differs from -O3`);
  }
  // PB15: -O1 and above keep one definition of the generated functions that are equal, and -O0 keeps every copy.
  const unoptimized = emit("-O0");
  assert.equal(forced(unoptimized).length, 0, "-O0 leaves the inlining of closures to the compiler");
  assert.equal(withoutGenerated(unoptimized), withoutGenerated(plain), "-O0: nothing but the copies of generated functions differs from -O3");
  // WebAssembly never has the attribute, so its IR is the same at every level but for those copies.
  const wasm = ["--target", "wasm32"];
  const reference = emit("-O3", wasm);
  assert.equal(forced(reference).length, 0, "WebAssembly never forces closures inline");
  for (const level of ["-Os", "-Oz"]) assert.equal(emit(level, wasm), reference, `wasm32 ${level}`);
  assert.equal(withoutGenerated(emit("-O0", wasm)), withoutGenerated(reference), "wasm32 -O0");
});

section("-O1 and above keep one definition of equal generated functions, and every level prints the same (PB15)", () => {
  // Two pairs of lambdas with one body each (one pair captures), and `Array.len` over two records of one layout.
  const library = [
    "record Meters { value: i64 }",
    "record Seconds { value: i64 }",
    "",
    "def apply :: (i64 -> i64) -> i64 -> i64 = \\f x -> f x",
    "",
    "export def run :: i64 -> i64 = \\seed ->",
    "    let meters = [Meters { value: seed }, Meters { value: seed + 1 }]",
    "    let seconds = [Seconds { value: seed }]",
    "    let offset = seed % 7",
    "    let one = apply (\\x -> x + 1) seed",
    "    let two = apply (\\y -> y + 1) one",
    "    let three = apply (\\x -> x * 3 + offset) two",
    "    let four = apply (\\y -> y * 3 + offset) three",
    "    Array.len meters * 1000 + Array.len seconds * 100 + four",
    "",
  ].join("\n");
  // The library is the WebAssembly module, which imports nothing; the program prints `run 5`.
  const project = join(directory, "merged");
  const program = join(directory, "merged-main");
  for (const [root, source] of [[project, library], [program, `${library}\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts (str (run 5))\n    0\n`]]) {
    mkdirSync(root);
    writeFileSync(join(root, "Main.tz"), source);
  }
  const reference = (seed) => {
    const offset = seed % 7n;
    const two = seed + 1n + 1n;
    const four = (two * 3n + offset) * 3n + offset;
    return 2n * 1000n + 1n * 100n + four;
  };
  const emit = (...args) => {
    const output = join(directory, `ir${counter++}.ll`);
    tsuzuri(["build", project, ...args, "--emit", "llvm", "-o", output]);
    return readFileSync(output, "utf8");
  };
  const lambdas = (ir) => (ir.match(/^define internal [^\n@]*@tz\.fn\.\$lambda\.\d+\(/gm) ?? []).length;
  const lengths = (ir) => (ir.match(/^define internal [^\n@]*@tz\.fn\.Array\.len\.\$mono\.\d+\(/gm) ?? []).length;
  // `-O0` is not optimized and keeps every copy; so does `-g`, for the lines of each lambda.
  for (const target of [[], ["--target", "wasm32"]]) {
    const every = emit("-O0", ...target);
    assert.equal(lengths(every), 2, `${target.join(" ")} -O0 has an instance for each record`);
    if (target.length === 0) {
      const debug = emit("-g");
      assert.deepEqual([lambdas(debug), lengths(debug)], [lambdas(every), lengths(every)], "-g keeps every copy");
    }
    // One lambda of each of the two pairs and one of the two instances are gone.
    for (const level of ["-O1", "-O2", "-O3", "-Os", "-Oz"]) {
      const ir = emit(level, ...target);
      assert.deepEqual([lambdas(every) - lambdas(ir), lengths(ir)], [2, 1], `${target.join(" ")} ${level} keeps one definition of each`);
      assert.equal(emit(level, ...target), ir, `${target.join(" ")} ${level} is deterministic`);
    }
  }
  for (const level of ["-O0", "-O1", "-O2", "-O3", "-Os", "-Oz"]) {
    const native = execute(build(program, [level]));
    assert.deepEqual([native.status, native.stdout], [0, `${reference(5n)}\n`], `native ${level}`);
    const exports = wasmInstance(build(project, ["--target", "wasm32", level], ".wasm"));
    for (const seed of [0n, 5n, 13n, 1000003n]) assert.equal(exports.tz_run(seed), reference(seed), `wasm32 ${level} run(${seed})`);
  }
});

section("size builds are deterministic and the cache keeps the levels apart", () => {
  const fingerprint = artifactFingerprint;
  // link.exe stamps the build time into a PE header, so only the other linkers promise equal bytes.
  if (process.platform !== "win32") {
    const cold = () => build(example("hello"), ["-Oz"], suffix, { ...env, TSUZURI_CACHE_DIR: join(directory, `cold${counter++}`) });
    assert.equal(fingerprint(cold()), fingerprint(cold()), "two cold -Oz builds are identical");
  }
  const first = {};
  for (const level of LEVELS) first[level] = build(example("hello"), [level]);
  // Had the cache key ignored the level, the -Oz build would have returned the -O3 artifact.
  assert.notEqual(fingerprint(first["-O3"]), fingerprint(first["-Oz"]), "-O3 and -Oz artifacts differ");
  for (const level of LEVELS) {
    assert.equal(fingerprint(build(example("hello"), [level])), fingerprint(first[level]), `a cache hit returns the ${level} artifact`);
  }
});

// A small library with integer and float text: its WASM module holds both formatters.
function wasmProject() {
  const project = join(directory, "wasm-project");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), [
    "def rec sum :: i64 -> i64 -> i64 = \\n total ->",
    "    if n <= 0 {",
    "        total",
    "    } else {",
    "        sum (n - 1) (total + n * n)",
    "    }",
    "",
    "export def total :: i64 -> i64 = \\n -> sum n 0",
    "",
    "export def label :: i64 -> i64 = \\n -> (str n).length",
    "",
    // A float's text is the numeric runtime, the largest part of a module that shows numbers.
    "export def shown :: f64 -> i64 = \\x -> (str x).length",
    "",
  ].join("\n"));
  return project;
}
const wasmResults = (file, level) => {
  const api = wasmInstance(file);
  assert.equal(api.tz_total(1000n), 333833500n, `${level} total`);
  assert.equal(api.tz_label(-123456n), 7n, `${level} label`);
  assert.equal(api.tz_shown(-1.25), 5n, `${level} shown`);
};

section("WASM modules at -Os and -Oz behave like -O3 and are smaller", () => {
  const project = wasmProject();
  const modules = Object.fromEntries(LEVELS.map((level) => [level, build(project, ["--target", "wasm32", level], ".wasm")]));
  for (const level of LEVELS) wasmResults(modules[level], level);
  const bytes = (level) => statSync(modules[level]).size;
  assert.ok(bytes("-Os") < bytes("-O3"), "-Os is smaller than -O3");
  assert.ok(bytes("-Oz") <= bytes("-Os"), "-Oz is not larger than -Os");
});

const nm = process.env.TSUZURI_NM ?? "nm";
// The local symbols of an object file (lowercase `nm` types; weak and unique symbols are not local), or null without `nm`.
function localSymbols(file) {
  const result = spawnSync(nm, ["-a", file], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (result.error || result.status !== 0) return null;
  return result.stdout.split("\n").filter((line) => /^\s*[0-9a-fA-F]*\s+[a-tx-z]\s/.test(line)).length;
}
// The names in the symbol table of an executable, without the underscore Mach-O puts before them, or null without `nm`.
function symbolNames(file) {
  const result = spawnSync(nm, ["-a", file], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (result.error || result.status !== 0) return null;
  return new Set(result.stdout.split("\n").map((line) => line.trim().split(/\s+/).at(-1)?.replace(/^_/, "")));
}

section("an executable with the runtime embedded is collected at link time like the default build", () => {
  // `point` shows floats, so it needs the numeric runtime's formatter but not its parser.
  const point = example("point");
  const plain = build(point, []);
  for (const extra of [["--no-cache"], ["--trap-info"]]) {
    const embedded = build(point, extra);
    assert.deepEqual(execute(embedded), execute(plain), `point ${extra.join(" ")} runs like the default build`);
    if (process.platform === "win32") continue; // no symbol table to read
    const symbols = symbolNames(embedded);
    if (symbols === null) continue;
    assert.ok(symbols.has("tsuzuri_soft_format"), "the formatter point needs is linked");
    assert.ok(!symbols.has("tsuzuri_soft_parse"), `the parser nothing calls is dropped from the ${extra.join(" ")} build`);
  }
});

section("non-concurrent native executables elide blocking-call hooks and writable __DATA,__data while objects and tzroutines keep them (PM17)", () => {
  const hello = example("hello");
  const helloO3 = build(hello, ["-O3"]);
  const helloNoCache = build(hello, ["-O3", "--no-cache"]);
  assert.equal(execute(helloO3).stdout.trim(), "5050");
  assert.equal(execute(helloNoCache).stdout.trim(), "5050");
  if (process.platform !== "win32") {
    for (const [label, file] of [["default -O3", helloO3], ["--no-cache -O3", helloNoCache]]) {
      const symbols = symbolNames(file);
      if (symbols === null) continue;
      assert.ok(!symbols.has("tsuzuri_blocking_enter_hook"), `${label} elides tsuzuri_blocking_enter_hook`);
      assert.ok(!symbols.has("tsuzuri_blocking_exit_hook"), `${label} elides tsuzuri_blocking_exit_hook`);
      assert.ok(!symbols.has("tsuzuri_small_shared"), `${label} elides weak tsuzuri_small_shared pointer`);
    }
    const helloObj = build(hello, ["-O3", "--emit", "object"], ".o");
    const objSymbols = symbolNames(helloObj);
    if (objSymbols !== null) {
      assert.ok(objSymbols.has("tsuzuri_blocking_enter_hook"), "--emit object preserves tsuzuri_blocking_enter_hook (S2)");
      assert.ok(objSymbols.has("tsuzuri_blocking_exit_hook"), "--emit object preserves tsuzuri_blocking_exit_hook (S2)");
    }
    const concurrent = build(example("tzroutines"), ["-O3"]);
    assert.equal(execute(concurrent).status, 0);
    const concurrentSymbols = symbolNames(concurrent);
    if (concurrentSymbols !== null) {
      assert.ok(concurrentSymbols.has("tsuzuri_blocking_enter_hook"), "tzroutines executable keeps tsuzuri_blocking_enter_hook (S1)");
      assert.ok(concurrentSymbols.has("tsuzuri_blocking_exit_hook"), "tzroutines executable keeps tsuzuri_blocking_exit_hook (S1)");
    }
    // Attribute-derived `@link(...)` libraries may call back from worker threads or hook blocking I/O.
    const attrLinked = join(directory, "pm17-attr-link");
    mkdirSync(attrLinked, { recursive: true });
    writeFileSync(
      join(attrLinked, "Main.tz"),
      [
        '@link("c")',
        'extern "abs" def c_abs :: i32 -> i32',
        "export def echo :: string -> i64 = \\s -> s.length",
        'do! IO.puts (str (c_abs (-42i32)))',
        "",
      ].join("\n"),
    );
    const attrExe = build(attrLinked, ["-O3"]);
    assert.equal(execute(attrExe).stdout.trim(), "42");
    const attrSymbols = symbolNames(attrExe);
    if (attrSymbols !== null) {
      assert.ok(attrSymbols.has("tsuzuri_small_shared"), "@link executable preserves tsuzuri_small_shared");
      assert.ok(attrSymbols.has("tsuzuri_blocking_enter_hook"), "@link executable preserves tsuzuri_blocking_enter_hook");
    }
  }
  if (process.platform === "darwin" && process.arch === "arm64") {
    assert.ok(statSync(helloO3).size <= 35000, `darwin-arm64 hello -O3 size ${statSync(helloO3).size} <= 35000 B`);
    const layout = spawnSync("size", ["-m", helloO3], { encoding: "utf8" });
    if (!layout.error && layout.status === 0) {
      assert.ok(!/Section __data:/m.test(layout.stdout), `darwin-arm64 hello -O3 has no __DATA,__data:\n${layout.stdout}`);
      assert.ok(!/Section __thread_vars:/m.test(layout.stdout), `darwin-arm64 hello -O3 has no __DATA,__thread_vars:\n${layout.stdout}`);
    }
  }
});

section("single-threaded executables eliminate remaining __DATA,__data across OS, stack, CPU, and fast backend while objects/concurrent/@link keep trap hooks (PM22)", () => {
  const helloO0 = build(example("hello"), ["-O0"]);
  assert.equal(execute(helloO0).stdout.trim(), "5050");
  const ioO3 = build(example("io"), ["-O3"]);
  assert.equal(execute(ioO3).status, 0);

  // Exercises non-tail recursion (stack.c), File.open/close + File.read_all (os.c file table + public allocator), and Checksum.crc32 (cpu.c).
  const full = join(directory, "pm22-full");
  mkdirSync(full, { recursive: true });
  writeFileSync(
    join(full, "Main.tz"),
    [
      "def rec fib :: i64 -> i64 = \\n ->",
      "    if n <= 1 then n else fib (n - 1) + fib (n - 2)",
      "",
      "def main :: unit -> i32 = \\() ->",
      '    let! wrote = File.writes "pm22.txt" "hello"',
      '    let! opened = File.open "pm22.txt" File.Read',
      "    let! closed = match opened with",
      "        | Result.Ok handle -> File.close handle",
      "        | Result.Error error -> IO.pure (Result.Error error)",
      '    let! loaded = File.read_all "pm22.txt"',
      "    let sum = match loaded with",
      "        | Result.Ok bytes -> Checksum.crc32 (ref bytes)",
      "        | Result.Error _ -> 0i32u",
      '    let! _ = File.rm "pm22.txt"',
      "    let ok = match (wrote, closed) with | (Result.Ok _, Result.Ok _) -> 1 | _ -> 0",
      '    do! IO.puts $"{ok}:{fib 10}:{sum}"',
      "    0",
      "",
    ].join("\n"),
  );
  const fullO0 = build(full, ["-O0"]);
  const fullO0Llvm = build(full, ["-O0", "--backend", "llvm"]);
  const fullO3 = build(full, ["-O3"]);
  const fullStrip = build(full, ["-O3", "--strip"]);
  const expectedOut = "1:55:907060870\n";
  for (const [label, exe] of [["-O0", fullO0], ["-O0 --backend llvm", fullO0Llvm], ["-O3", fullO3], ["-O3 --strip", fullStrip]]) {
    const res = spawnSync(exe, [], { cwd: directory, encoding: "utf8", timeout: 120000 });
    assert.ifError(res.error);
    assert.equal(res.status, 0, `${label}\n${res.stderr}`);
    assert.equal(res.stdout.replaceAll("\r\n", "\n"), expectedOut, label);
  }

  if (process.platform !== "win32") {
    // Confirm pm22-full actually links stack.c and os.c's handle-table symbols (not dead-stripped).
    const fullO3Syms = symbolNames(fullO3);
    if (fullO3Syms !== null) {
      assert.ok(fullO3Syms.has("tz_stack_install"), "pm22-full links stack.c (tz_stack_install)");
      assert.ok(fullO3Syms.has("tsuzuri_os_open"), "pm22-full links os.c file table (tsuzuri_os_open)");
    }
    // `--emit object` keeps tsuzuri_trap_hooks (public ABI / host trap boundary linking).
    const fullObj = build(full, ["-O3", "--emit", "object"], ".o");
    const objSyms = symbolNames(fullObj);
    if (objSyms !== null) {
      assert.ok(objSyms.has("tsuzuri_trap_hooks"), "--emit object preserves tsuzuri_trap_hooks");
    }
    // Concurrent tzroutines executable keeps tsuzuri_trap_hooks when it reaches public allocator.
    const concurrentOs = join(directory, "pm22-concurrent-os");
    mkdirSync(concurrentOs, { recursive: true });
    writeFileSync(
      join(concurrentOs, "Main.tz"),
      [
        "def main :: unit -> i32 = \\() ->",
        "    let seed = 3",
        "    let results = Routine.scope (ref seed) 2 (\\s idx -> deref s + idx)",
        '    let! r = File.read_all "missing-pm22-file"',
        "    let tag = match r with | Result.Ok _ -> 1 | Result.Error _ -> 0",
        '    do! IO.puts $"{results[0] + results[1]}:{tag}"',
        "    0",
        "",
      ].join("\n"),
    );
    const concExe = build(concurrentOs, ["-O3"]);
    assert.equal(execute(concExe).stdout.trim(), "7:0");
    const concSyms = symbolNames(concExe);
    if (concSyms !== null) {
      assert.ok(concSyms.has("tsuzuri_trap_hooks"), "concurrent executable preserves tsuzuri_trap_hooks");
      assert.ok(concSyms.has("tsuzuri_small_shared"), "concurrent executable preserves tsuzuri_small_shared");
      assert.ok(concSyms.has("tsuzuri_blocking_enter_hook"), "concurrent executable preserves blocking hooks");
    }
    // `@link` executable that calls File.read_all preserves tsuzuri_trap_hooks, tsuzuri_small_shared, and blocking hooks.
    const attrOs = join(directory, "pm22-attr-link-os");
    mkdirSync(attrOs, { recursive: true });
    writeFileSync(
      join(attrOs, "Main.tz"),
      [
        '@link("c")',
        'extern "abs" def c_abs :: i32 -> i32',
        "def main :: unit -> i32 = \\() ->",
        '    let! r = File.read_all "missing-pm22-attr"',
        "    let tag = match r with | Result.Ok _ -> 1 | Result.Error _ -> 0",
        '    do! IO.puts $"{c_abs (-9i32)}:{tag}"',
        "    0",
        "",
      ].join("\n"),
    );
    const attrOsExe = build(attrOs, ["-O3"]);
    assert.equal(execute(attrOsExe).stdout.trim(), "9:0");
    const attrOsSyms = symbolNames(attrOsExe);
    if (attrOsSyms !== null) {
      assert.ok(attrOsSyms.has("tsuzuri_trap_hooks"), "@link executable with File.read_all preserves tsuzuri_trap_hooks");
      assert.ok(attrOsSyms.has("tsuzuri_small_shared"), "@link executable preserves tsuzuri_small_shared");
      assert.ok(attrOsSyms.has("tsuzuri_blocking_enter_hook"), "@link executable preserves blocking hooks");
    }
  }

  if (process.platform === "darwin" && process.arch === "arm64") {
    for (const [label, file] of [
      ["hello -O0", helloO0],
      ["io -O3", ioO3],
      ["full -O0", fullO0],
      ["full -O0 --backend llvm", fullO0Llvm],
      ["full -O3", fullO3],
      ["full -O3 --strip", fullStrip],
    ]) {
      const layout = spawnSync("size", ["-m", file], { encoding: "utf8" });
      if (!layout.error && layout.status === 0) {
        assert.ok(!/Section __data:/m.test(layout.stdout), `darwin-arm64 ${label} has no __DATA,__data:\n${layout.stdout}`);
      }
    }
  }
});

section("--strip drops the local symbols and leaves the program as it is", () => {
  const project = example("hello");
  for (const extra of [[], ["--no-cache"], ["-Oz"]]) {
    const plain = build(project, extra);
    const stripped = build(project, [...extra, "--strip"]);
    assert.deepEqual(execute(stripped), execute(plain), `hello ${extra.join(" ")} --strip runs like the unstripped build`);
    if (process.platform === "win32") continue; // a Windows link is left as it is
    assert.ok(statSync(stripped).size <= statSync(plain).size, "the stripped executable is not larger");
    const before = localSymbols(plain), after = localSymbols(stripped);
    if (before === null) continue;
    assert.ok(after <= before, `local symbols: ${before} before, ${after} after`);
    if (process.platform === "darwin") {
      assert.equal(after, 0, "no local symbol is left in a Mach-O executable");
      if (extra.includes("--no-cache")) assert.ok(before > 0, "the unstripped embedded build has local symbols to drop");
      // Only a linker that signs its output (Apple silicon) leaves a signature for --strip to keep valid.
      const original = spawnSync("codesign", ["-v", plain], { encoding: "utf8" });
      if (!original.error && original.status === 0) {
        const signature = spawnSync("codesign", ["-v", stripped], { encoding: "utf8" });
        assert.equal(signature.status, 0, `the stripped executable keeps a valid signature: ${signature.stderr}`);
      }
    }
  }
  // The trap table comes from the source map, not from symbols.
  const traps = [];
  for (const extra of [[], ["--strip"]]) {
    const output = join(directory, `trap${counter++}${suffix}`);
    tsuzuri(["build", example("point"), "--trap-info", ...extra, "-o", output]);
    traps.push(readFileSync(`${output}.trap.json`, "utf8"));
    assert.equal(execute(output).status, 0);
  }
  assert.equal(traps[0], traps[1], "--strip leaves the trap table unchanged");
});

// The integer types, their widths, and the values whose text is hard to get right: the extremes, the
// neighbors of powers of ten and of two, and, for the wide types, the parts of the 128-bit split.
const INTEGER_TYPES = [8, 16, 32, 64, 128].flatMap((bits) => [false, true].map((signed) => ({ bits, signed,
  name: `i${bits}${signed ? "" : "u"}`,
  low: signed ? -(1n << BigInt(bits - 1)) : 0n, high: (1n << BigInt(bits - (signed ? 1 : 0))) - 1n })));
function integerValues({ bits, signed, low, high }) {
  const values = new Set([low, low + 1n, high - 1n, high, 0n, 1n, 9n, 10n, 99n, 100n, 127n, 128n, 255n, 256n]);
  for (const exponent of [3n, 4n, 5n, 9n, 10n, 18n, 19n, 20n, 37n, 38n]) {
    for (const delta of [-1n, 0n, 1n]) values.add(10n ** exponent + delta);
  }
  for (const exponent of [7n, 8n, 15n, 16n, 31n, 32n, 63n, 64n, 65n, 127n]) values.add(2n ** exponent - 1n);
  for (const value of [...values]) if (signed) values.add(-value);
  return [...values].filter((value) => value >= low && value <= high).sort((left, right) => (left < right ? -1 : left > right ? 1 : 0));
}
const literal = (value, { name }) => `${value}${name}`;

section("integers print the same text in str and interpolation at every level", () => {
  const lines = [], expected = [];
  for (const [index, type] of INTEGER_TYPES.entries()) {
    const values = integerValues(type);
    lines.push(`    let values${index} = [${values.map((value) => literal(value, type)).join(", ")}]`,
      `    for value in values${index} do`, "        do! IO.puts (str value)", '        do! IO.puts $"{value}"');
    for (const value of values) expected.push(value.toString(), value.toString());
  }
  const project = join(directory, "integer-project");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), ["def main :: unit -> i32 = \\() ->", ...lines, "    0", ""].join("\n"));
  const text = expected.join("\n") + "\n";
  for (const level of ["-O0", "-O3", "-Os", "-Oz"]) {
    const result = execute(build(project, [level]));
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.replaceAll("\r\n", "\n"), text, `native ${level}`);
  }
  // `run` links the formatter into the module with the trap table: the other path.
  assert.equal(tsuzuri(["run", project, "-O0"]).stdout.replaceAll("\r\n", "\n"), text);
});

section("the top-level result of an integer expression is written by the integer formatter", () => {
  for (const type of INTEGER_TYPES) {
    for (const value of [type.low, type.high, 0n]) {
      const project = join(directory, `result-${counter++}`);
      mkdirSync(project, { recursive: true });
      writeFileSync(join(project, "Main.tz"), `${literal(value, type)}\n`);
      const ir = join(directory, `result${counter++}.ll`);
      tsuzuri(["build", project, "--emit", "llvm", "-o", ir]);
      assert.ok(!readFileSync(ir, "utf8").includes("tsuzuri_soft_"), `${type.name}: no numeric runtime`);
      for (const level of ["-O0", "-Oz"]) {
        assert.equal(execute(build(project, [level])).stdout.trim(), value.toString(), `${type.name} ${value} ${level}`);
      }
    }
  }
});

section("an integer-only WASM module carries no numeric tables and its integer text has the right length", () => {
  const exports = INTEGER_TYPES.filter(({ bits }) => bits <= 64).map(({ name }) =>
    `export def length_${name} :: ${name} -> i64 = \\x -> (str x).length`);
  const project = join(directory, "wasm-integers");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), exports.join("\n") + "\n");
  const withFloat = join(directory, "wasm-float");
  mkdirSync(withFloat, { recursive: true });
  writeFileSync(join(withFloat, "Main.tz"), exports.join("\n") + "\nexport def length_f64 :: f64 -> i64 = \\x -> (str x).length\n");
  const size = (file) => statSync(file).size;
  for (const level of ["-O0", "-O3", "-Oz"]) {
    const integers = build(project, ["--target", "wasm32", level], ".wasm");
    const floats = build(withFloat, ["--target", "wasm32", level], ".wasm");
    assert.ok(size(integers) * 2 < size(floats), `${level}: ${size(integers)} bytes without the numeric runtime, ${size(floats)} with it`);
    const api = wasmInstance(integers);
    for (const type of INTEGER_TYPES.filter(({ bits }) => bits <= 64)) {
      for (const value of integerValues(type)) {
        // WebAssembly wraps the argument to the width of the parameter: a Number to 32 bits, a BigInt to 64.
        const argument = type.bits === 64 ? value : Number(value);
        assert.equal(api[`tz_length_${type.name}`](argument), BigInt(value.toString().length), `${level} ${type.name} ${value}`);
      }
    }
  }
});

// What Parse.parse makes of a text, from the grammar of the language reference: an optional sign, then decimal
// digits, "0x" and hexadecimal digits, or "0b" and binary digits, with a single "_" allowed between two digits,
// within the type's range and 4096 units. Written here again with BigInt for the programs the compiler builds.
const INTEGER_TEXT = /^[+-]?(?:[0-9](?:_?[0-9])*|0x[0-9a-fA-F](?:_?[0-9a-fA-F])*|0b[01](?:_?[01])*)$/;
function parseReference(text, { signed, low, high }) {
  if (text.length === 0 || text.length > 4096 || !INTEGER_TEXT.test(text)) return null;
  const negative = text.startsWith("-");
  if (negative && !signed) return null;
  const magnitude = BigInt(text.replace(/^[+-]/, "").replaceAll("_", ""));
  const value = negative ? -magnitude : magnitude;
  return value >= low && value <= high ? value : null;
}
// What a format hole shows: the sign ("+" asked for or "-"), then the digits of the magnitude in the base.
const specReference = (value, base, plus = false, upper = false) => {
  const digits = (value < 0n ? -value : value).toString(base);
  return (value < 0n ? "-" : plus ? "+" : "") + (upper ? digits.toUpperCase() : digits);
};
const INVALID_TEXTS = ["", "+", "-", "_1", "1_", "1__0", "+-1", "-+1", "++1", "0x", "0b", "-0x", "0x_1", "0xg", "0b2", "0X1",
  "0B1", " 1", "1 ", "00x1", "0x0x1", "1e3", "1.5", "０", "１２", "٣", "Ā", "\u0130", "\u0178"];

section("integer Parse and format specs print the same at every level and match the reference", () => {
  const lines = [], expected = [];
  for (const [index, type] of INTEGER_TYPES.entries()) {
    const values = integerValues(type);
    const texts = [...INVALID_TEXTS, "0".repeat(4095) + "1", "0".repeat(4097), "0x" + "0".repeat(4094), "0x" + "0".repeat(4095)];
    for (const value of [...values, type.low - 1n, type.high + 1n, type.high * 2n + 1n]) {
      const magnitude = value < 0n ? -value : value;
      const sign = value < 0n ? "-" : "";
      const digits = magnitude.toString();
      texts.push(value.toString(), sign + "0x" + magnitude.toString(16), sign + "0X" + magnitude.toString(16).toUpperCase(),
        sign + "0b" + magnitude.toString(2), (value < 0n ? "-" : "+") + "00" + digits,
        sign + "0x" + magnitude.toString(16).toUpperCase().split("").join("_"), digits.split("").join("_"));
    }
    lines.push(`    for text in [${texts.map((text) => JSON.stringify(text)).join(", ")}] do`,
      `        let parsed${index}: Maybe<${type.name}> = Parse.parse (ref text)`,
      `        do! IO.puts (if Maybe.is_none (ref parsed${index}) then "none" else str (Maybe.get parsed${index}))`);
    for (const text of texts) expected.push(String(parseReference(text, type) ?? "none"));
    lines.push(`    let values${index} = [${values.map((value) => literal(value, type)).join(", ")}]`,
      `    for value in values${index} do`,
      '        do! IO.puts $"{value:+}|{value:x}|{value:X}|{value:o}|{value:b}|{value:5}|{value:+6}"');
    for (const value of values) {
      expected.push([specReference(value, 10, true), specReference(value, 16), specReference(value, 16, false, true),
        specReference(value, 8), specReference(value, 2), value.toString().padStart(5),
        specReference(value, 10, true).padStart(6)].join("|"));
    }
  }
  const project = join(directory, "integer-parse-project");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), ["def main :: unit -> i32 = \\() ->", ...lines, "    0", ""].join("\n"));
  const text = expected.join("\n") + "\n";
  for (const level of ["-O0", "-O3", "-Os", "-Oz"]) {
    const result = execute(build(project, [level]));
    assert.equal(result.status, 0, result.stderr);
    const lines = result.stdout.replaceAll("\r\n", "\n").split("\n");
    const reference = text.split("\n");
    assert.equal(lines.length, reference.length, `native ${level}: lines`);
    for (const [number, line] of reference.entries()) assert.equal(lines[number], line, `native ${level}: line ${number + 1}`);
  }
  // `run` links the runtime into the module with the trap table: the other path.
  assert.equal(tsuzuri(["run", project, "-O0"]).stdout.replaceAll("\r\n", "\n"), text);
  // None of it needs the numeric runtime, nor the ASCII copy and 4 KiB buffer that parser used to take.
  const ir = join(directory, `parse${counter++}.ll`);
  tsuzuri(["build", project, "--emit", "llvm", "-o", ir]);
  const emitted = readFileSync(ir, "utf8");
  assert.ok(!emitted.includes("tsuzuri_soft_"), "no numeric runtime");
  assert.ok(!emitted.includes("call i1 @tz.string.to_ascii("), "no ASCII copy of the text");
});

section("a float still uses the numeric runtime to parse, with the ASCII copy", () => {
  const project = join(directory, "float-parse");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), [
    "def main :: unit -> i32 = \\() ->",
    '    let parsed: Maybe<f64> = Parse.parse (ref "2.5")',
    "    do! IO.puts (str (Maybe.get parsed))",
    '    let spec = $"{Maybe.get parsed:.3}"',
    "    do! IO.puts spec",
    "    0",
    "",
  ].join("\n"));
  const ir = join(directory, `float-parse${counter++}.ll`);
  tsuzuri(["build", project, "--emit", "llvm", "-o", ir]);
  const emitted = readFileSync(ir, "utf8");
  const userIr = (() => {
    const out = [];
    let skip = false;
    for (const line of emitted.replaceAll("\r\n", "\n").split("\n")) {
      if (line.startsWith("define weak hidden ") || (line.startsWith("define hidden ") && line.includes("@tz.weak."))) skip = true;
      if (!skip) out.push(line);
      if (skip && line === "}") skip = false;
    }
    return out.join("\n");
  })();
  assert.ok(userIr.includes("call i32 @tsuzuri_soft_parse(") && userIr.includes("call i32 @tsuzuri_soft_format_fixed_small("));
  assert.ok(!userIr.includes("call i32 @tsuzuri_soft_format_spec("), "fixed-point hole uses dedicated entry point");
  assert.ok(userIr.includes("call i1 @tz.string.to_ascii("));
  assert.equal(execute(build(project, ["-Oz"])).stdout.replaceAll("\r\n", "\n"), "2.5\n2.500\n");
});

section("a fixed-point-only float program does not link Schubfach tables or shortest/exponent formatters (PM25)", () => {
  const project = join(directory, "fixed-only");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), [
    "def main :: unit -> i32 = \\() ->",
    "    let x = 1.23456789",
    '    do! IO.puts $"{x:.6f}"',
    "    0",
    "",
  ].join("\n"));
  const ir = join(directory, `fixed-only-${counter++}.ll`);
  tsuzuri(["build", project, "--emit", "llvm", "-o", ir]);
  const userIr = (() => {
    const out = [];
    let skip = false;
    for (const line of readFileSync(ir, "utf8").replaceAll("\r\n", "\n").split("\n")) {
      if (line.startsWith("define weak hidden ") || (line.startsWith("define hidden ") && line.includes("@tz.weak."))) skip = true;
      if (!skip) out.push(line);
      if (skip && line === "}") skip = false;
    }
    return out.join("\n");
  })();
  assert.ok(userIr.includes("call i32 @tsuzuri_soft_format_fixed_small("));
  assert.ok(!userIr.includes("call i32 @tsuzuri_soft_format_spec("));
  const binary = build(project, ["-O3"]);
  assert.equal(execute(binary).stdout.replaceAll("\r\n", "\n"), "1.234568\n");
  if (process.platform !== "win32") {
    const syms = execute("nm", ["-n", binary]).stdout;
    for (const dead of ["tzrt_schubfach_g", "tsuzuri_soft_format_spec", "format_exponent", "format_float", "format_binary_fast"]) {
      assert.ok(!syms.includes(dead), `unexpected dead symbol ${dead} linked into fixed-only binary`);
    }
  }
  const wasmProj = join(directory, "wasm-fixed-only");
  mkdirSync(wasmProj, { recursive: true });
  writeFileSync(join(wasmProj, "Main.tz"), 'export def value :: f64 -> i64\nfn value x = ($"{x:.6f}").length\n');
  const wasmFile = build(wasmProj, ["--target", "wasm32", "-O3"], ".wasm");
  const mod = new WebAssembly.Module(readFileSync(wasmFile));
  assert.deepEqual(WebAssembly.Module.imports(mod), []);
  assert.equal(new WebAssembly.Instance(mod).exports.tz_value(1.23456789), 8n);
});

section("an integer-only WASM module parses and formats specs without the numeric runtime", () => {
  const types = INTEGER_TYPES.filter(({ bits }) => bits <= 64);
  // Each export parses the text of its own argument in decimal, hexadecimal, and binary and returns the sum of the
  // three parses, so a wrong digit, base, sign, or range anywhere changes the answer.
  const body = types.flatMap(({ name }) => [
    `export def round_${name} :: ${name} -> i64 = \\x ->`,
    "    let decimal = str x",
    '    let hexadecimal = $"0x{x:x}"',
    '    let binary = $"0b{x:b}"',
    `    let first: Maybe<${name}> = Parse.parse (ref decimal)`,
    `    let second: Maybe<${name}> = Parse.parse (ref hexadecimal)`,
    `    let third: Maybe<${name}> = Parse.parse (ref binary)`,
    "    if Maybe.is_none (ref first) || Maybe.is_none (ref second) || Maybe.is_none (ref third) then 0 else",
    "        (Maybe.get first) as i64 + (Maybe.get second) as i64 + (Maybe.get third) as i64",
  ]);
  const project = join(directory, "wasm-parse");
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "Main.tz"), body.join("\n") + "\n");
  const withFloat = join(directory, "wasm-parse-float");
  mkdirSync(withFloat, { recursive: true });
  writeFileSync(join(withFloat, "Main.tz"), body.join("\n") +
    '\nexport def parse_f64 :: i64 -> i64 = \\n ->\n    let parsed: Maybe<f64> = Parse.parse (ref (str n))\n    int (Maybe.get parsed)\n');
  const size = (file) => statSync(file).size;
  for (const level of ["-O0", "-O3", "-Oz"]) {
    const integers = build(project, ["--target", "wasm32", level], ".wasm");
    const floats = build(withFloat, ["--target", "wasm32", level], ".wasm");
    assert.ok(size(integers) + 16384 < size(floats), `${level}: ${size(integers)} bytes without the numeric runtime, ${size(floats)} with it`);
    const api = wasmInstance(integers);
    for (const type of types) {
      for (const value of integerValues(type)) {
        // A negative value has no "0x" text that parses back to it, so its binary and hexadecimal parses fail.
        if (value < 0n) continue;
        const argument = type.bits === 64 ? value : Number(value);
        assert.equal(BigInt.asIntN(64, api[`tz_round_${type.name}`](argument)), BigInt.asIntN(64, value * 3n), `${level} ${type.name} ${value}`);
      }
    }
  }
});

// A stand-in for Binaryen's wasm-opt: it logs its arguments, answers --version with a version taken from the
// environment, and writes its input back with one extra custom section, so a test sees what ran and what came out.
function fakeWasmOpt(name) {
  const file = join(directory, name);
  writeFileSync(file, `#!${process.execPath}
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
const args = process.argv.slice(2);
appendFileSync(process.env.FAKE_WASM_OPT_LOG, JSON.stringify(args) + "\\n");
if (args[0] === "--version") { console.log("wasm-opt version fake-" + (process.env.FAKE_WASM_OPT_VERSION ?? "1")); process.exit(0); }
if (process.env.FAKE_WASM_OPT_FAIL) { console.error("fake wasm-opt failed"); process.exit(3); }
const output = args[args.indexOf("-o") + 1];
const name = Buffer.from("fake-opt");
writeFileSync(output, Buffer.concat([readFileSync(args[0]), Buffer.from([0, name.length + 1, name.length]), name]));
`);
  chmodSync(file, 0o755);
  return file;
}
const customSections = (file, name) => WebAssembly.Module.customSections(new WebAssembly.Module(readFileSync(file)), name).length;

section("--wasm-opt runs the named wasm-opt on request only, and the cache knows the tool", () => {
  if (process.platform === "win32") return; // the stand-in is a script
  const project = wasmProject();
  const log = join(directory, "wasm-opt.log");
  const fake = fakeWasmOpt("fake-wasm-opt.mjs");
  const environment = (extra = {}) => ({ ...env, TSUZURI_WASM_OPT: fake, FAKE_WASM_OPT_LOG: log, ...extra });
  const calls = () => (existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(line)) : []);
  const runs = () => calls().filter((args) => args[0] !== "--version");
  const wasm = ["--target", "wasm32", "-Oz"];
  // Without the flag the tool is never looked at, whatever the environment says.
  const plain = build(project, wasm, ".wasm", environment());
  assert.deepEqual(calls(), []);
  assert.equal(customSections(plain, "fake-opt"), 0);
  // With it, the linked module goes through -Oz with the features the module uses, and the result is the artifact.
  const optimized = build(project, [...wasm, "--wasm-opt"], ".wasm", environment());
  assert.equal(runs().length, 1);
  const [input, flag, produced, level, ...features] = runs()[0];
  assert.ok(input.length > 0 && flag === "-o" && produced.endsWith("optimized.wasm") && level === "-Oz", JSON.stringify(runs()[0]));
  assert.deepEqual(features, ["--enable-bulk-memory", "--enable-sign-ext", "--enable-nontrapping-float-to-int",
    "--enable-mutable-globals", "--enable-multivalue", "--enable-reference-types"]);
  assert.equal(customSections(optimized, "fake-opt"), 1);
  wasmResults(optimized, "-Oz --wasm-opt");
  // SIMD adds its feature.
  const before = runs().length;
  build(project, [...wasm, "--wasm-feature", "simd128", "--wasm-opt"], ".wasm", environment());
  assert.equal(runs().length, before + 1);
  assert.ok(runs().at(-1).includes("--enable-simd"));
  // The whole-build cache keys on the tool: the same build is a hit, another version of the tool is a miss.
  // (Where the linker's identity cannot be read, the cache is off and both builds run the tool.)
  const count = runs().length;
  build(project, [...wasm, "--wasm-opt"], ".wasm", environment());
  if (runs().length === count) {
    build(project, [...wasm, "--wasm-opt"], ".wasm", environment({ FAKE_WASM_OPT_VERSION: "2" }));
    assert.equal(runs().length, count + 1, "another version of wasm-opt is another cache entry");
  }
});

section("--wasm-opt reports a missing or failing wasm-opt as E2002 with a hint, and never looks for one on its own", () => {
  const project = wasmProject();
  const hint = "install Binaryen or set TSUZURI_WASM_OPT to the wasm-opt executable";
  const missing = join(directory, "no-such-wasm-opt");
  const output = join(directory, `missing${counter++}.wasm`);
  const result = tsuzuri(["build", project, "--target", "wasm32", "--wasm-opt", "-o", output],
    { environment: { ...env, TSUZURI_WASM_OPT: missing }, status: 1 });
  assert.ok(result.stderr.includes(`error[E2002]: cannot execute '${missing}'`), result.stderr);
  assert.ok(result.stderr.includes(hint), result.stderr);
  assert.ok(!existsSync(output), "no module is published when wasm-opt cannot run");
  if (process.platform === "win32") return; // the rest needs a script
  const fake = fakeWasmOpt("failing-wasm-opt.mjs");
  const log = join(directory, "failing.log");
  const failing = join(directory, `failing${counter++}.wasm`);
  const failure = tsuzuri(["build", project, "--target", "wasm32", "--wasm-opt", "-o", failing],
    { environment: { ...env, TSUZURI_WASM_OPT: fake, FAKE_WASM_OPT_LOG: log, FAKE_WASM_OPT_FAIL: "1" }, status: 1 });
  assert.ok(failure.stderr.includes(`error[E2002]: '${fake}' failed`), failure.stderr);
  assert.ok(failure.stderr.includes("fake wasm-opt failed") && failure.stderr.includes(hint), failure.stderr);
  assert.ok(!existsSync(failing), "no module is published when wasm-opt fails");
  // A wasm-opt on PATH is used when asked for and is not found when not.
  const directoryOnPath = join(directory, "on-path");
  mkdirSync(directoryOnPath, { recursive: true });
  writeFileSync(join(directoryOnPath, "wasm-opt"), readFileSync(fake));
  chmodSync(join(directoryOnPath, "wasm-opt"), 0o755);
  const pathLog = join(directory, "on-path.log");
  const onPath = { ...env, PATH: `${directoryOnPath}${delimiter}${process.env.PATH}`, FAKE_WASM_OPT_LOG: pathLog };
  delete onPath.TSUZURI_WASM_OPT;
  build(project, ["--target", "wasm32"], ".wasm", onPath);
  assert.ok(!existsSync(pathLog), "an installed wasm-opt is not run without --wasm-opt");
  assert.equal(customSections(build(project, ["--target", "wasm32", "--wasm-opt"], ".wasm", onPath), "fake-opt"), 1);
});

section("a real wasm-opt makes the module smaller and keeps its imports, exports, and results", () => {
  // Only where Binaryen is installed (the stand-in above does not need it): TSUZURI_TEST_WASM_OPT or PATH.
  const tool = process.env.TSUZURI_TEST_WASM_OPT ?? "wasm-opt";
  const version = spawnSync(tool, ["--version"], { encoding: "utf8" });
  if (version.error || version.status !== 0) {
    console.log("  (no wasm-opt: set TSUZURI_TEST_WASM_OPT to run the real-tool check)");
    return;
  }
  const project = wasmProject();
  const real = { ...env, TSUZURI_WASM_OPT: tool };
  for (const level of ["-O3", "-Oz"]) {
    const plain = build(project, ["--target", "wasm32", level], ".wasm", real);
    const optimized = build(project, ["--target", "wasm32", level, "--wasm-opt"], ".wasm", real);
    assert.ok(statSync(optimized).size < statSync(plain).size, `${level}: ${statSync(optimized).size} < ${statSync(plain).size}`);
    wasmResults(optimized, `${level} --wasm-opt`);
    const [left, right] = [plain, optimized].map((file) => new WebAssembly.Module(readFileSync(file)));
    assert.deepEqual(WebAssembly.Module.imports(right), WebAssembly.Module.imports(left));
    assert.deepEqual(WebAssembly.Module.exports(right).map(({ name, kind }) => `${name}:${kind}`).sort(),
      WebAssembly.Module.exports(left).map(({ name, kind }) => `${name}:${kind}`).sort());
    assert.equal(new WebAssembly.Instance(right).exports.memory.buffer.byteLength,
      new WebAssembly.Instance(left).exports.memory.buffer.byteLength);
  }
});

section("the option errors of --strip", () => {
  const fails = (args, message) => {
    const result = tsuzuri(args, { status: 2 });
    assert.ok(result.stderr.includes(`error[E2000]: ${message}`), `${args.join(" ")}\n${result.stderr}`);
  };
  const hello = example("hello");
  fails(["build", hello, "--strip", "--strip"], "strip specified more than once");
  fails(["run", hello, "--strip"], "--strip is only valid with build");
  fails(["test", hello, "--strip"], "--strip is only valid with build");
  fails(["build", hello, "--strip", "-g"], "--strip cannot be combined with --debug-info: a debugger needs the symbols");
  fails(["build", hello, "--strip", "--emit", "object"], "--strip requires native executable output (--emit exe)");
  fails(["build", hello, "--strip", "--target", "wasm32"],
    "--strip requires a native executable; WASM output is already stripped unless --debug-info is used");
  assert.match(tsuzuri(["--help"]).stdout, /--strip\s+Link a native executable without its local symbols/);
});

section("the option errors of --wasm-opt", () => {
  const fails = (args, message) => {
    const result = tsuzuri(args, { status: 2 });
    assert.ok(result.stderr.includes(`error[E2000]: ${message}`), `${args.join(" ")}\n${result.stderr}`);
  };
  const hello = example("hello");
  fails(["build", hello, "--target", "wasm32", "--wasm-opt", "--wasm-opt"], "wasm-opt specified more than once");
  fails(["run", hello, "--wasm-opt"], "--wasm-opt is only valid with build");
  fails(["build", hello, "--wasm-opt"], "--wasm-opt requires WASM output (--target wasm32, --emit wasm)");
  fails(["build", hello, "--target", "wasm32", "--emit", "object", "--wasm-opt"], "--wasm-opt requires WASM output (--target wasm32, --emit wasm)");
  fails(["build", hello, "--target", "wasm32", "--wasm-feature", "threads", "--wasm-opt"],
    "--wasm-opt cannot be combined with --wasm-feature threads");
  assert.match(tsuzuri(["--help"]).stdout, /--wasm-opt\s+Run Binaryen's wasm-opt -Oz/);
  assert.match(tsuzuri(["--help"]).stdout, /TSUZURI_WASM_OPT\s+Binaryen optimizer/);
});

section("the option errors of -Os and -Oz", () => {
  const fails = (args, message) => {
    const result = tsuzuri(args, { status: 2 });
    assert.ok(result.stderr.includes(`error[E2000]: ${message}`), `${args.join(" ")}\n${result.stderr}`);
  };
  for (const level of ["-Os", "-Oz"]) {
    fails(["test", example("hello"), level], "test supports -O0 to -O3; use -Os or -Oz with build or run");
    fails(["bench", example("hello"), level], "bench supports -O0 to -O3; use -Os or -Oz with build or run");
    fails(["check", example("hello"), level], "check does not use an optimization level");
    fails(["build", example("hello"), "-O3", level], "optimization specified more than once");
    fails(["repl", level], "repl takes no paths; supported options are -O0 to -O3");
    fails(["script", level, example("hello")], "script accepts -O0 to -O3");
  }
  fails(["build", example("hello"), "-Ot"], "unknown option '-Ot'; use --help");
  const help = tsuzuri(["--help"]).stdout;
  assert.match(help, /-Os, -Oz\s+Optimize for size/);
});

section("direct literal, integer, and bool IO.puts/IO.print elide UTF-8 conversion and heap-small (PM24)", () => {
  const hello = example("hello");
  for (const [label, extra] of [["default -O3", ["-O3"]], ["--no-cache -O3", ["-O3", "--no-cache"]]]) {
    const exe = build(hello, extra);
    assert.equal(execute(exe).stdout.trim(), "5050", `hello ${label}`);
    if (process.platform !== "win32") {
      const symbols = symbolNames(exe);
      if (symbols !== null) {
        for (const name of symbols) {
          assert.ok(
            !name.includes("Utf8String.of_str")
              && !name.includes("tz.utf8string.from_string.bulk")
              && !name.includes("tz.string.concat_into")
              && !name.startsWith("tsuzuri_small_"),
            `hello ${label} should not link ${name}`,
          );
        }
      }
    }
  }
  const direct = join(directory, "pm24-direct");
  const general = join(directory, "pm24-general");
  mkdirSync(direct, { recursive: true });
  mkdirSync(general, { recursive: true });
  writeFileSync(join(direct, "Main.tz"), 'def main :: own unit -> i32 = \\() ->\n    do! IO.puts "hello"\n    do! IO.puts 5050i64\n    do! IO.puts true\n    0\n');
  writeFileSync(join(general, "Main.tz"), 'def main :: own unit -> i32 = \\() ->\n    let a = IO.puts "hello"\n    let b = IO.puts 5050i64\n    let c = IO.puts true\n    do! a\n    do! b\n    do! c\n    0\n');
  const runWasmIo = (file) => {
    const chunks = [];
    let instance;
    const mod = new WebAssembly.Module(readFileSync(file));
    instance = new WebAssembly.Instance(mod, {
      tsuzuri_io: {
        write(dest, ptr, len) {
          assert.equal(dest, 1);
          chunks.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, ptr, Number(len))));
          return 0;
        },
      },
    });
    assert.equal(instance.exports.tsuzuri_main(), 0);
    return Buffer.concat(chunks).toString("utf8");
  };
  for (const level of ["-O3", "-Oz"]) {
    const directWasm = build(direct, ["--target", "wasm32", level], ".wasm");
    const generalWasm = build(general, ["--target", "wasm32", level], ".wasm");
    assert.equal(runWasmIo(directWasm), "hello\n5050\ntrue\n", `direct wasm32 ${level}`);
    assert.equal(runWasmIo(generalWasm), "hello\n5050\ntrue\n", `general wasm32 ${level}`);
    assert.ok(
      statSync(directWasm).size < statSync(generalWasm).size,
      `wasm32 ${level}: direct (${statSync(directWasm).size} B) < general (${statSync(generalWasm).size} B)`,
    );
  }
});

function inspectMachoLayout(file) {
  const otool = spawnSync("otool", ["-l", file], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  assert.ifError(otool.error);
  assert.equal(otool.status, 0, `otool -l ${file}\n${otool.stderr}`);
  const size = spawnSync("size", ["-m", file], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  assert.ifError(size.error);
  assert.equal(size.status, 0, `size -m ${file}\n${size.stderr}`);
  let dataFilesize = 0;
  const dataSections = [];
  let dyldCmd = null;
  for (const block of otool.stdout.split(/^Load command \d+$/m).slice(1)) {
    const cmd = /^\s+cmd\s+(\S+)$/m.exec(block)?.[1] ?? "";
    if (cmd === "LC_DYLD_INFO_ONLY" || cmd === "LC_DYLD_CHAINED_FIXUPS") {
      dyldCmd = cmd;
    } else if (cmd === "LC_SEGMENT_64" && /^\s+segname\s+__DATA$/m.test(block)) {
      const filesizeMatch = /^\s+filesize\s+(\d+)$/m.exec(block);
      assert.ok(filesizeMatch, `missing filesize in __DATA segment of ${file}`);
      dataFilesize = Number(filesizeMatch[1]);
      for (const sectionBlock of block.split(/^Section$/m).slice(1)) {
        const sect = /^\s+sectname\s+(\S+)$/m.exec(sectionBlock)?.[1];
        if (sect) dataSections.push(sect);
      }
    }
  }
  return {
    bytes: statSync(file).size,
    dataFilesize,
    dataSections,
    dyldCmd,
    sizeOutput: size.stdout,
    otoolOutput: otool.stdout,
  };
}

function runBundleMode() {
  const manifest = resolve(compiler, "..", "..", "manifest.json");
  assert.ok(existsSync(manifest), `--bundle requires a distribution manifest at ${manifest}`);
  const bundleEnv = { ...env };
  for (const key of ["TSUZURI_CLANG", "TSUZURI_LLD", "TSUZURI_WASM_LD"]) {
    delete bundleEnv[key];
  }
  const info = tsuzuri(["toolchain", "info"], { environment: bundleEnv });
  assert.match(
    info.stdout,
    /^TSUZURI_CLANG:\s+bundled\b/m,
    `expected bundled TSUZURI_CLANG in toolchain info:\n${info.stdout}`,
  );
  if (process.platform !== "darwin" || process.arch !== "arm64") {
    console.log("Size (--bundle): Mach-O size check applies to darwin-arm64 only; bundled toolchain verified.");
    return;
  }
  const floatFormat = join(directory, "bundle-float-format");
  mkdirSync(floatFormat, { recursive: true });
  writeFileSync(
    join(floatFormat, "Main.tz"),
    [
      "def main :: unit -> i32 = \\() ->",
      "    let x = 3.14159",
      '    let text = $"{x:.2}"',
      "    do! IO.puts text",
      "    0",
      "",
    ].join("\n"),
  );
  const cases = [
    ["examples/hello", example("hello"), (out) => assert.equal(out.trim(), "5050")],
    ["examples/point", example("point"), (out) => assert.ok(out.length > 0)],
    ["float-format", floatFormat, (out) => assert.equal(out.trim(), "3.14")],
  ];
  for (const [label, project, checkOutput] of cases) {
    const exe = build(project, ["-O3"], suffix, bundleEnv);
    const ran = execute(exe);
    assert.equal(ran.status, 0, `${label} -O3 execution failed:\n${ran.stderr}`);
    checkOutput(ran.stdout);
    const layout = inspectMachoLayout(exe);
    console.log(
      `Bundle size (${label} -O3): ${layout.bytes} B, __DATA filesize=${layout.dataFilesize}, __DATA sections=[${layout.dataSections.join(", ")}], dyld=${layout.dyldCmd ?? "none"}`,
    );
    assert.equal(
      layout.dataFilesize,
      0,
      `bundled darwin-arm64 ${label} -O3 must have __DATA filesize 0 (got ${layout.dataFilesize}, sections=[${layout.dataSections.join(", ")}])`,
    );
    assert.equal(
      layout.dyldCmd,
      "LC_DYLD_CHAINED_FIXUPS",
      `bundled darwin-arm64 ${label} -O3 must use LC_DYLD_CHAINED_FIXUPS:\n${layout.otoolOutput}`,
    );
    assert.ok(
      !/Section __data:/m.test(layout.sizeOutput),
      `bundled darwin-arm64 ${label} -O3 has no __DATA,__data:\n${layout.sizeOutput}`,
    );
    assert.ok(
      !/Section __la_symbol_ptr:/m.test(layout.sizeOutput),
      `bundled darwin-arm64 ${label} -O3 has no __DATA,__la_symbol_ptr:\n${layout.sizeOutput}`,
    );
    if (label === "examples/hello") {
      assert.ok(
        layout.bytes <= 35000,
        `bundled darwin-arm64 hello -O3 size ${layout.bytes} <= 35000 B`,
      );
    }
  }
  console.log("Size: bundled darwin-arm64 Mach-O layout (--bundle) passed");
}

let failed = 0;
// TSUZURI_TEST_SECTION=text runs only the sections whose name contains the text.
const only = process.env.TSUZURI_TEST_SECTION ?? "";
try {
  if (bundleMode) {
    runBundleMode();
  } else {
    for (const [name, body] of sections) {
      if (!name.includes(only)) continue;
      try {
        body();
        console.log(`Size: ${name} passed`);
      } catch (error) {
        failed += 1;
        console.error(`Size: ${name} FAILED`);
        console.error(error);
      }
    }
  }
} finally {
  rmSync(directory, { recursive: true, force: true });
}
if (failed) process.exit(1);
