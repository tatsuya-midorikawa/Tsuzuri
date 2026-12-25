// PM05 Phase 2: --allocator small, end to end, on native 64-bit targets.
// Usage: node tests/small_allocator.mjs [compiler] [--unit]
// `--unit` only builds and runs tests/heap_small_test.c (the unit tests of src/runtime/heap-small.c) and needs no compiler.
// The unit tests also run with AddressSanitizer + UBSan and ThreadSanitizer (not on Windows); TSUZURI_NO_SANITIZERS=1 leaves
// those two out, and so does a clang whose sanitizer runtime does not start (see sanitizerProblem).
import assert from "node:assert/strict";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { buildFreeProbe, countFrees } from "../benchmarks/run-handoff.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const unitOnly = args.includes("--unit");
const compiler = resolve(args.find((argument) => !argument.startsWith("--")) ?? join(root, "target/debug/tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const windows = process.platform === "win32";
const suffix = windows ? ".exe" : "";
const threadFlags = windows ? [] : ["-pthread"];
const mathFlags = windows ? [] : ["-lm"];

function execute(program, programArguments, success = true, environment = {}) {
  const result = spawnSync(program, programArguments, { cwd: root, encoding: "utf8", timeout: 600_000, maxBuffer: 32 * 1024 * 1024, env: { ...process.env, ...environment } });
  if (result.error) throw result.error;
  if (success) assert.equal(result.status, 0, `${program} ${programArguments.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const cli = (arguments_, environment) => {
  const result = spawnSync(compiler, arguments_, { cwd: root, encoding: "utf8", timeout: 600_000, maxBuffer: 32 * 1024 * 1024, env: { ...process.env, ...environment } });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${compiler} ${arguments_.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
};
// Command-line errors end with status 2; errors found while building, with status 1.
function rejects(arguments_, message, status = 2) {
  const result = execute(compiler, arguments_, false);
  assert.equal(result.status, status, `${arguments_.join(" ")}\n${result.stderr}`);
  assert.match(result.stderr, /error\[E2000\]/, arguments_.join(" "));
  assert.ok(result.stderr.includes(message), `${arguments_.join(" ")}\n${result.stderr}`);
}

const work = mkdtempSync(join(tmpdir(), "tsuzuri-small-allocator-"));
// A sanitizer runtime that this clang cannot start must not fail the run: the Homebrew LLVM 21 of the macOS CI builds sanitizer
// programs that never start (an empty AddressSanitizer program hangs, an empty ThreadSanitizer program dies with SIGSEGV), so no
// unit test could say anything. TSUZURI_NO_SANITIZERS=1 leaves the sanitizer variants out without trying them (tests/net.mjs
// does the same); otherwise an empty program built with the same flags decides, so that a hang or a crash of the unit tests
// themselves under a working sanitizer still fails. The plain variants and -O3 always run and always decide.
const sanitizers = process.env.TSUZURI_NO_SANITIZERS !== "1";
function sanitizerProblem(name, flags) {
  const source = join(work, "empty.c"), binary = join(work, `empty-${name}${suffix}`);
  writeFileSync(source, "int main(void) { return 0; }\n");
  const built = spawnSync(clang, [...flags, ...threadFlags, source, "-o", binary], { cwd: root, encoding: "utf8", timeout: 120_000 });
  if (built.error || built.status !== 0) return null; // the build of the unit tests below reports it
  const result = spawnSync(binary, [], { cwd: root, encoding: "utf8", timeout: 30_000, killSignal: "SIGKILL", env: { ...process.env, ASAN_OPTIONS: "detect_leaks=0" } });
  const what = "an empty program built with the same flags";
  if (result.error?.code === "ETIMEDOUT") return `${what} did not exit within 30 s`;
  if (result.signal) return `${what} was killed by ${result.signal}`;
  if (result.status !== 0) return `${what} exited with status ${result.status}: ${result.stderr.split("\n").find((line) => line.trim()) ?? ""}`;
  return null;
}
function skipped(name, why) {
  console.log(`small allocator unit tests (${name}) skipped: ${why}`);
  // GitHub Actions shows this next to the job instead of leaving it in the log.
  if (process.env.GITHUB_ACTIONS) console.log(`::warning::small allocator unit tests (${name}) skipped: ${why}`);
}
try {
  // The unit tests: every class, the boundaries, chains and flushes, regions, resize, failing malloc, the address limit,
  // random operations against a model, and four threads that hand blocks to each other. Plain, then with sanitizers.
  const variants = [["O0", ["-O0"], false], ["O3", ["-O3"], false]];
  if (!windows) variants.push(["asan-ubsan", ["-O1", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"], true], ["tsan", ["-O1", "-fsanitize=thread"], true]);
  for (const [name, flags, sanitized] of variants) {
    if (sanitized) {
      const why = sanitizers ? sanitizerProblem(name, flags) : "TSUZURI_NO_SANITIZERS=1";
      if (why) { skipped(name, why); continue; }
    }
    const binary = join(work, `heap-small-${name}${suffix}`);
    execute(clang, ["-std=c11", "-g", "-fno-strict-aliasing", "-Wall", "-Wextra", ...flags, ...threadFlags, join(root, "tests/heap_small_test.c"), "-o", binary]);
    // The allocator never returns its tables and the test zeroes the state that points at them, which LeakSanitizer (on by
    // default on Linux) would report; the program-level checks below look at the leaks that matter.
    const result = execute(binary, [], false, { ASAN_OPTIONS: "detect_leaks=0" });
    // A sanitizer that cannot start on this machine (a TSan that rejects its address-space layout) says so before a test runs.
    if (result.status !== 0 && /FATAL: \w*Sanitizer/.test(result.stderr) && !/WARNING: \w*Sanitizer|Assertion failed|runtime error/.test(result.stderr)) {
      skipped(name, result.stderr.split("\n").find((line) => /FATAL/.test(line)));
      continue;
    }
    assert.equal(result.status, 0, `${name}\n${result.stdout}\n${result.stderr}`);
    assert.match(result.stdout, /heap_small_test: ok/, name);
    console.log(`small allocator unit tests (${name}) passed`);
  }
  if (unitOnly) process.exit(0);

  const grow = join(work, "grow");
  mkdirSync(grow);
  writeFileSync(join(grow, "Grow.tz"), `export def grow :: i64 -> i64
fn grow count =
    let mut values: Vec<i64> = Vec.empty()
    for index in 1i64 ..= count do values = Vec.push_owned index values
    let result = Vec.to_array values
    Array.sum ref result
`);
  const library = join(grow, "Grow.tz");
  const build = (source, extra, output) => cli(["build", source, ...extra, "--no-cache", "-o", output]);

  // A. What it cannot be combined with.
  const native = "--allocator small requires a native target; WebAssembly modules keep their own heap";
  rejects(["build", library, "--target", "wasm32", "--allocator", "small", "-o", join(work, "x.wasm")], native);
  rejects(["build", library, "--target", "wasm64", "--allocator", "small", "-o", join(work, "x.wasm")], native);
  rejects(["build", library, "--emit", "wgsl", "--allocator", "small", "-o", join(work, "x.wgsl")], "--allocator small requires executable, object, shared library, LLVM IR, or header output");
  rejects(["build", library, "--emit", "object", "--trap-mode", "return", "--allocator", "small", "-o", join(work, "x.o")], "--trap-mode return keeps its own tracked allocator");
  rejects(["build", library, "--emit", "object", "--freestanding", "--allocator", "small", "-o", join(work, "x.o")], "--freestanding requires --allocator host");
  rejects(["run", library, "--allocator", "small"], "--allocator is only valid with build");

  // B. The IR: deterministic, the C library only for blocks over 512 bytes and for the regions, no mmap and no thread library,
  // one thread-local variable, and the default IR does not mention the size classes.
  const first = join(work, "small.ll"), second = join(work, "small-again.ll"), plain = join(work, "plain.ll"), system = join(work, "system.ll");
  build(library, ["--emit", "llvm", "--allocator", "small"], first);
  build(library, ["--emit", "llvm", "--allocator", "small"], second);
  build(library, ["--emit", "llvm"], plain);
  build(library, ["--emit", "llvm", "--allocator", "system"], system);
  const smallIr = readFileSync(first, "utf8");
  assert.equal(smallIr, readFileSync(second, "utf8"), "the IR is deterministic");
  assert.equal(readFileSync(system, "utf8"), readFileSync(plain, "utf8"), "--allocator system is the default");
  assert.ok(!readFileSync(plain, "utf8").includes("tsuzuri_small"), "the default IR has no size classes");
  const declared = (smallIr.match(/^declare .*$/gm) ?? []).map((line) => line.match(/@([^\s(]+)\(/)[1]);
  assert.equal(new Set(declared).size, declared.length, "declarations are deduplicated");
  assert.ok(declared.includes("malloc") && declared.includes("realloc") && declared.includes("free"));
  assert.equal((smallIr.match(/^@.* thread_local .*global /gm) ?? []).length, 1, "one thread-local variable");
  assert.ok(!/@(aligned_alloc|posix_memalign|mmap|munmap|calloc|pthread_\w+)\b/.test(smallIr), "no system call or thread library");
  assert.ok(/^define internal noalias ptr @tz\.alloc\(i64 %size\)/m.test(smallIr) && /^@tsuzuri_small_shared = weak hidden (?:global|alias)/m.test(smallIr));

  // B2. LLVM treats the entry points like malloc and free: an allocation that is freed unread disappears, one that escapes
  // stays a call. The allocation and its free are in different helpers, as in a program: the inliner has already seen
  // each helper alone, so this holds only while the entry points are calls (noinline in the generated IR) with attributes.
  const probe = join(work, "probe.ll");
  writeFileSync(probe, `${smallIr}
@probe_sink = global ptr null
define internal ptr @probe_make(i64 %x) {
  %p = call ptr @tz.alloc(i64 24)
  store i64 %x, ptr %p
  ret ptr %p
}
define internal i64 @probe_take(ptr %p) {
  %v = load i64, ptr %p
  call void @tz.free(ptr %p)
  ret i64 %v
}
define i64 @probe_pair(i64 %x) {
  %p = call ptr @probe_make(i64 %x)
  %v = call i64 @probe_take(ptr %p)
  ret i64 %v
}
define void @probe_escape(i64 %x) {
  %p = call ptr @probe_make(i64 %x)
  store ptr %p, ptr @probe_sink
  ret void
}
`);
  for (const optimization of ["-O2", "-O3"]) {
    const optimized = execute(clang, [optimization, "-Wno-override-module", "-S", "-emit-llvm", "-x", "ir", probe, "-o", "-"]).stdout;
    const body = (name) => optimized.match(new RegExp(`^define [^\\n]*@${name}\\(.*?^}`, "ms"))?.[0] ?? assert.fail(`${name} is missing`);
    assert.ok(!/\bcall\b/.test(body("probe_pair")), `${optimization}: an allocation freed unread is removed\n${body("probe_pair")}`);
    assert.ok(/call [^\n]*@tsuzuri_small_alloc\(/.test(body("probe_escape")), `${optimization}: an escaping allocation stays\n${body("probe_escape")}`);
  }

  // C. Executables, with the cache: PM15 defaults standalone native executables (without Domain) to `small`,
  // while `--allocator system` keeps the system allocator and Domain executables stay on `system`.
  // Use an allocating program (examples/hello is allocation-free after PM24 direct IO lowering).
  const program = join(work, "alloc-default-src");
  mkdirSync(program);
  writeFileSync(
    join(program, "Main.tz"),
    [
      "def main :: unit -> i32 = \\() ->",
      "    let mut v: Vec<i64> = Vec.empty()",
      "    for i in 0i64 ..< 64i64 do",
      "        v = Vec.push_owned i v",
      "    do! IO.puts (str (Vec.len (ref v)))",
      "    0",
      "",
    ].join("\n"),
  );
  const cache = join(work, "cache");
  const executables = {};
  for (const allocator of ["system", "small"]) {
    const output = join(work, `hello-${allocator}${suffix}`);
    cli(["build", program, "--allocator", allocator, "-o", output], { TSUZURI_CACHE_DIR: cache });
    executables[allocator] = output;
    if (!windows) assert.equal(/tsuzuri_small/.test(execute("nm", [output]).stdout), allocator === "small", `${allocator} symbols`);
  }
  const defaultExe = join(work, `hello-default${suffix}`);
  cli(["build", program, "-o", defaultExe], { TSUZURI_CACHE_DIR: cache });
  if (!windows) assert.ok(/tsuzuri_small/.test(execute("nm", [defaultExe]).stdout), "default native exe uses small allocator");
  assert.deepEqual(readFileSync(defaultExe), readFileSync(executables.small), "default native exe matches --allocator small");
  assert.equal(execute(executables.small, []).stdout, execute(executables.system, []).stdout);
  const again = join(work, `hello-small-again${suffix}`);
  cli(["build", program, "--allocator", "small", "-o", again], { TSUZURI_CACHE_DIR: cache });
  assert.deepEqual(readFileSync(again), readFileSync(executables.small), "a second build of the same program is the same artifact");
  assert.notDeepEqual(readFileSync(executables.small), readFileSync(executables.system), "the allocator is part of the build");

  // PM15 S2: a native executable using Domain.run stays on the system allocator automatically when --allocator is omitted.
  const domainDir = join(work, "domain-default-src");
  mkdirSync(domainDir);
  writeFileSync(join(domainDir, "Main.tz"), `let r = Domain.run (\\() -> 42i64)\nmatch r with | Result.Ok v -> v | Result.Error _ -> 0\n`);
  const domainExe = join(work, `domain-default-bin${suffix}`);
  cli(["build", domainDir, "--no-cache", "-o", domainExe]);
  if (!windows) assert.ok(!/tsuzuri_small/.test(execute("nm", [domainExe]).stdout), "Domain executable defaults to system allocator");
  assert.equal(execute(domainExe, []).stdout.trim(), "42");

  // D. The fixtures of the other suites, and a program whose blocks cross threads, through objects built with --allocator small:
  // the answers are the ones of tests/primitives.mjs and the ones worked out below, and afterwards every block that was cut from a
  // region is back in a cache or in the central stack (tsuzuri_small_stats is for tests; it is hidden, so it is only reachable from the
  // program it is linked into).
  const header = (source, name, extra) => {
    const path = join(work, `tz-${name}.h`);
    cli(["build", source, "--emit", "header", ...extra, "-o", path]);
    return path;
  };
  const host = (name, body) => {
    const path = join(work, `${name}-host.c`);
    writeFileSync(path, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include "tz-${name}.h"
void tsuzuri_small_stats(uint64_t *out);
static uint64_t carved, regions;
static void settled(void) {
    uint64_t stats[5];
    tsuzuri_small_stats(stats);
    assert(stats[0] == stats[1]);
    assert(stats[0] >= carved);
    carved = stats[0];
    regions = stats[2];
}
int main(void) {
${body}
    printf("carved=%llu regions=%llu\\n", (unsigned long long)carved, (unsigned long long)regions);
    return 0;
}
`);
    return path;
  };
  // The program of tests/primitives.mjs without its generated numeric references.
  const primitives = join(work, "primitives");
  mkdirSync(primitives);
  for (const [from, to] of [["currying/Functions.tz", "Curried.tz"], ["currying/Classes.tt", "Classes.tt"], ["arrays/Arrays.tz", "Arrays.tz"], ["lists/Lists.tz", "Lists.tz"], ["primitives/Main.tz", "Main.tz"]]) {
    copyFileSync(join(root, "tests/fixtures", from), join(primitives, to));
  }
  // Parallel.init runs its chunks on tzroutines of other threads, and a tzroutine frees the array it owns where it runs.
  const threaded = join(work, "threaded");
  mkdirSync(threaded);
  writeFileSync(join(threaded, "Main.tz"), `export def parallel_sum :: own i64 -> i64
fn parallel_sum count =
    let squares = Parallel.init count (\\i -> i * i)
    Array.sum (ref squares)

export def owned_results :: i64
fn owned_results =
    let prefix = "owned"
    let results = Parallel.init 2 (\\i -> if i == 0 { prefix + "!" } else { "second" })
    results[0].length + results[1].length

export def list_results :: i64
fn list_results =
    let results = Parallel.init 2 (\\i -> if i == 0 { [|1, 2|] } else { [|20, 40|] })
    results[0][1] + results[1][1]

export def heap_cycles :: own i64 -> i64
fn heap_cycles count = cycles count 0

def rec cycles :: own i64 -> own i64 -> i64
fn rec cycles n sum =
    if n == 0 { sum }
    else {
        let values = new [i64](1024, \\i -> i + n);
        let results: Channel<i64> = Channel.make 1;
        let out = Channel.share results;
        tzroutine {
            Channel.send out values[n % 1024]
        };
        let result = match Channel.recv results with
            | Maybe.Some value -> value
            | Maybe.None -> 0;
        cycles (n - 1) (sum + result)
    }

export def parallel_cycles :: own i64 -> i64
fn parallel_cycles count = repeated count 0

def rec repeated :: own i64 -> own i64 -> i64
fn rec repeated n sum =
    if n == 0 { sum }
    else {
        let results = Parallel.init 8 (\\i -> if i % 2 == 0 { "even" } else { "odd" });
        repeated (n - 1) (sum + results[0].length + results[1].length)
    }

// PM15 S1: cross-thread alloc-on-M1 / free-on-M2 churn across size classes (16..512 bytes) via Channel.
export def cross_thread_churn :: own i64 -> i64
fn cross_thread_churn count =
    let ch: Channel<Vec<i64>> = Channel.make 64
    let tx1 = Channel.share ch
    let tx2 = Channel.share ch
    let half = count / 2
    tzroutine {
        for i in 0i64 ..< half do
            let len = 2 + (i % 60)
            let mut v: Vec<i64> = Vec.with_cap len
            for k in 0i64 ..< len do v = Vec.push_owned (i + k) v
            Channel.send tx1 v
    }
    tzroutine {
        for i in half ..< count do
            let len = 2 + (i % 60)
            let mut v: Vec<i64> = Vec.with_cap len
            for k in 0i64 ..< len do v = Vec.push_owned (i + k) v
            Channel.send tx2 v
    }
    let mut received = 0i64
    for _i in 0i64 ..< count do
        match Channel.recv ch with
        | Maybe.Some v -> received = received + Vec.len (ref v)
        | Maybe.None -> ()
    received
`);
  // TZ14: a program that calls Parallel.* and spawns nothing (the program above spawns). The outer callback runs on the helper
  // tzroutines of 10 chunks and waits for its inner Parallel.init of 2 chunks; with 8 Ps the helpers often go on on another
  // thread, where -O3 used the cache of the thread that they left (a crash; a data race under TSan) while tsuzuri_small_realloc was
  // inlined into the callback.
  const nested = join(work, "nested");
  mkdirSync(nested);
  writeFileSync(join(nested, "Main.tz"), `export def nested_growth :: own i64 -> i64
fn nested_growth count =
    let outer = Parallel.init count (\\i -> grown i)
    Array.sum (ref outer)

def grown :: i64 -> i64
fn grown i =
    let mut values: Vec<i64> = Vec.empty()
    for k in 1 ..= 40 do
        values = Vec.add k values
    let inner = Parallel.init 8192 (\\j -> j + i)
    let shift = Array.sum (ref inner)
    for k in 1 ..= 40 do
        values = Vec.add (k + shift) values
    let mut total = 0i64
    for k in 0 ..< Vec.len (ref values) do
        total = total + values[k]
    total
`);
  // Its helpers may wait (the nested Parallel.init), so tsuzuri_small_realloc stays out of line (the header of heap-small.ll with
  // noinline before its brace); a program whose helpers cannot wait keeps the header as it is (tests/allocator.rs).
  const nestedIr = join(work, "nested.ll");
  build(nested, ["--emit", "llvm", "--allocator", "small"], nestedIr);
  const realloc = readFileSync(join(root, "src/runtime/heap-small.ll"), "utf8").split(/\r?\n/).find((line) => line.startsWith("define internal ptr @tsuzuri_small_realloc("));
  const nestedRealloc = readFileSync(nestedIr, "utf8").split(/\r?\n/).filter((line) => line.startsWith("define internal ptr @tsuzuri_small_realloc("));
  assert.deepEqual(nestedRealloc.map((line) => line.replace(' "probe-stack"="inline-asm"', "").replace(" uwtable", "")), [realloc.replace(/ \{$/, " noinline {")], "nested: tsuzuri_small_realloc is noinline");
  // PM11 + TZ14: @tz.alloc.fast reads @tsuzuri_small_tc, so waiting Parallel.* helpers keep it noinline too.
  const nestedFast = readFileSync(nestedIr, "utf8").split(/\r?\n/).filter((line) => line.startsWith("define internal noalias ptr @tz.alloc.fast("));
  assert.equal(nestedFast.length, 1, "nested defines @tz.alloc.fast once");
  assert.ok(nestedFast[0].includes(" noinline "), `nested: @tz.alloc.fast must be noinline: ${nestedFast[0]}`);
  // PR61: round r of tests/fixtures/moved_values holds n = r % 7 elements. It adds 1 + n to the total, or 1 + 2n if r % 3 is 0,
  // and makes n + 2 blocks (two Vecs and n names) unless n is 0.
  const moved = join(root, "tests/fixtures/moved_values"), movedRounds = 3000;
  const movedSizes = Array.from({ length: movedRounds }, (_, round) => round % 7);
  const movedTotal = movedSizes.reduce((total, size, round) => total + 1 + (round % 3 === 0 ? 2 * size : size), 0);
  const movedBlocks = movedSizes.reduce((total, size) => total + (size > 0 ? size + 2 : 0), 0);
  const fixtures = {
    moved: { source: moved, body: `    assert(tz_moved_total(${movedRounds}) == ${movedTotal}); settled();` },
    grow: { source: library, body: "    assert(tz_grow(100) == 5050); settled(); assert(tz_grow(0) == 0); settled(); assert(tz_grow(20000) == 200010000); settled();" },
    primitives: {
      source: primitives,
      body: `    assert(tz_ownership_stress(200000) == 512); settled();
    for (int i = 0; i < 500; ++i) { int n = i % 64; assert(tz_coalescing(n) == 16 * (3 * n + 3)); }
    settled();
    assert(tz_curried_churn(40000) == 2160054); settled();
    assert(tz_array_churn(100000) == 8); settled();
    assert(tz_list_churn(100000) == 8); settled();
    assert(tz_strings(1) == 18 && tz_strings(0) == 17); settled();`,
    },
    threaded: {
      source: threaded,
      // parallel_sum(c) = 0^2 + ... + (c-1)^2 = c(c-1)(2c-1)/6; heap_cycles(2048) is the sum of (n % 1024) + n over n = 1..2048,
      // 1047552 + 2098176; parallel_cycles(128) adds "even" (4) and "odd" (3) per round; owned_results is "owned!" and "second",
      // list_results 2 + 40.
      body: `    assert(tz_parallel_sum(257) == 5625216); settled();
    assert(tz_heap_cycles(2048) == 3145728); settled();
    assert(tz_parallel_cycles(128) == 896); settled();
    assert(tz_owned_results() == 12 && tz_list_results() == 42); settled();
    assert(tz_cross_thread_churn(4000) > 0); settled();`,
      environments: [{}, { TSUZURI_MAXPROCS: "8" }],
    },
    nested: {
      source: nested,
      // grown(i) is (1 + ... + 40) plus the sum of k + shift over k = 1..40, where shift, the sum of j + i over j < 8192, is
      // 33550336 + 8192 i: 1640 + 40 * shift. nested_growth(40000) is 40000 * 1342015080 + 327680 * (0 + ... + 39999).
      body: "    assert(tz_nested_growth(40000) == 315818049600000LL); settled();",
      environments: [{}, { TSUZURI_MAXPROCS: "8" }],
    },
  };
  // A Windows COFF object cannot embed the runtime that these programs need (E2002: the trap runtime; the tzroutine scheduler),
  // so Windows runs the unit tests (including their threads), the IR checks, and the executables of section C, not these objects.
  for (const [name, { source, body, environments = [{}] }] of windows ? [] : Object.entries(fixtures)) {
    const headerPath = header(source, name, ["--allocator", "small"]);
    assert.ok(headerPath);
    for (const optimization of ["-O0", "-O3"]) {
      const object = join(work, `${name}${optimization}.o`);
      build(source, ["--emit", "object", "--allocator", "small", optimization], object);
      const binary = join(work, `${name}${optimization}${suffix}`);
      execute(clang, ["-std=c11", "-O1", `-I${work}`, host(name, body), object, ...threadFlags, ...mathFlags, "-o", binary]);
      for (const environment of environments) {
        const output = execute(binary, [], true, environment).stdout.trim();
        const match = /^carved=(\d+) regions=(\d+)$/.exec(output);
        const label = `${name} ${optimization}${Object.entries(environment).map(([key, value]) => ` ${key}=${value}`).join("")}`;
        // The size classes were used: something was cut from at least one region.
        assert.ok(match && Number(match[1]) > 0 && Number(match[2]) >= 1, `${label}: ${output}`);
        console.log(`small allocator: ${label} ${output}`);
      }
    }
  }

  // E. The path of an allocation that finds a block in the thread's cache has no atomic instruction: the atomic operations
  // (the try-lock, the registry's publication) are all in functions that the fast path only calls when the cache is empty.
  const disassembler = windows ? null : process.env.TSUZURI_OBJDUMP ?? "objdump";
  const objdump = disassembler && spawnSync(disassembler, ["--version"], { encoding: "utf8" });
  if (objdump && !objdump.error && objdump.status === 0) {
    const object = join(work, "primitives-O3.o");
    const listing = execute(disassembler, ["-d", "--no-show-raw-insn", object]).stdout;
    const body = listing.split(/\n(?=[0-9a-f]+ <)/).find((part) => /^[0-9a-f]+ <_?tz_coalescing>/.test(part));
    assert.ok(body, "tz_coalescing is in the object");
    assert.ok(!/\b(ldaxr|stlxr|ldxr|stxr|swp\w*|cas\w*|ldadd\w*|ldset\w*|lock|xchg|cmpxchg|dmb)\b/.test(body), "no read-modify-write instruction in the fast path of tz_coalescing");
  } else {
    console.log("small allocator: no disassembler, the fast-path check is skipped");
  }

  // F. A program that links two objects has one allocator state: the stats, which come from one of the two copies of the code,
  // see the blocks that both objects cut. (A Windows linker refuses two weak definitions of one symbol without a COMDAT, so
  // two Tsuzuri objects do not link there at all.)
  if (!windows) {
    const objects = [];
    for (const [name, source] of [["a", `export def make_a :: i64 -> i64
fn make_a count =
    let mut values: Vec<i64> = Vec.empty()
    for index in 1i64 ..= count do values = Vec.push_owned index values
    let result = Vec.to_array values
    Array.sum ref result
`], ["b", `// Keep \`sum_all\` uninlined so PR71 stream fusion does not eliminate the 48-byte block this test measures.
@inline(never)
private def sum_all :: ref [i64] -> i64
fn sum_all values = Array.sum ref values

export def make_b :: i64 -> i64
fn make_b count =
    let values = new [i64](count, \\index -> index)
    sum_all ref values
`]]) {
      const directory = join(work, `two-${name}`);
      mkdirSync(directory);
      writeFileSync(join(directory, "Main.tz"), source);
      const object = join(work, `two-${name}.o`);
      build(directory, ["--emit", "object", "--allocator", "small", "-O3"], object);
      objects.push(object);
    }
    const two = join(work, "two-host.c");
    writeFileSync(two, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
int64_t tz_make_a(int64_t);
int64_t tz_make_b(int64_t);
void tsuzuri_small_stats(uint64_t *out);
int main(int argc, char **argv) {
    char which = argc > 1 ? argv[1][0] : 'c';
    if (which != 'b') assert(tz_make_a(20) == 210);
    if (which != 'a') assert(tz_make_b(5) == 10);
    uint64_t stats[5];
    tsuzuri_small_stats(stats);
    assert(stats[0] == stats[1]);
    printf("%llu\\n", (unsigned long long)stats[2]);
    return 0;
}
`);
    const twoBinary = join(work, "two-host");
    execute(clang, ["-std=c11", "-O1", two, ...objects, ...threadFlags, ...mathFlags, "-o", twoBinary]);
    const regionsOf = (which) => Number(execute(twoBinary, [which]).stdout);
    // The Vec grows by doubling through blocks of 32 bytes and up, the array of 5 integers is one block of 48 bytes: each
    // object cuts regions for a class the other never uses, so one shared state holds more regions than either alone.
    const [onlyA, onlyB, both] = [regionsOf("a"), regionsOf("b"), regionsOf("c")];
    assert.ok(onlyA >= 1 && onlyB >= 1 && both > onlyA && both > onlyB, `regions: a ${onlyA}, b ${onlyB}, both ${both}`);
    console.log(`small allocator: two objects share one state (regions ${onlyA} + ${onlyB} -> ${both})`);
  }

  // G. A shared library has its own allocator (strong definitions bound locally, GC81): the host loads it and calls it.
  if (!windows) {
    const library_ = join(work, process.platform === "darwin" ? "libgrow.dylib" : "libgrow.so");
    build(library, ["--emit", "shared", "--allocator", "small"], library_);
    const loader = join(work, "loader.c");
    writeFileSync(loader, `#undef NDEBUG
#include <assert.h>
#include <dlfcn.h>
#include <stdint.h>
int main(void) {
    void *handle = dlopen("${library_.replaceAll("\\", "\\\\")}", RTLD_NOW);
    assert(handle);
    int64_t (*grow)(int64_t) = (int64_t (*)(int64_t))dlsym(handle, "tz_grow");
    assert(grow && grow(100) == 5050 && grow(20000) == 200010000);
    return dlclose(handle);
}
`);
    const loaded = join(work, "loader");
    execute(clang, ["-std=c11", loader, ...(process.platform === "darwin" ? [] : ["-ldl"]), "-o", loaded]);
    execute(loaded, []);
  }

  // H. PM11: at -O3, constant small allocations inline @tz.alloc.fast (folding size-class math and
  // CSE'ing @llvm.threadlocal.address across consecutive allocations in one function); at -O0 and
  // -Oz, calls stay on @tz.alloc to avoid code-size bloat.
  const fastProbeDir = join(work, "fast_probe");
  mkdirSync(fastProbeDir);
  writeFileSync(join(fastProbeDir, "Main.tz"), `
union Tree = Leaf | Node of Tree * Tree
def rec build :: own i64 -> Tree
fn rec build d = if d == 0 then Leaf else Node (build (d - 1), build (d - 1))
export def make_two :: own i64 -> i64
fn make_two d =
    let a = build d
    let b = build d
    match (a, b) with
    | (Leaf, Leaf) -> 0
    | _ -> 1
`);
  for (const [opt, expectFast] of [["-O3", true], ["-O0", false], ["-Oz", false]]) {
    const ll = join(work, `fast-probe${opt}.ll`);
    build(fastProbeDir, ["--emit", "llvm", "--allocator", "small", opt], ll);
    const ir = readFileSync(ll, "utf8");
    assert.equal(ir.includes("call ptr @tz.alloc.fast(") || ir.includes("call nonnull ptr @tz.alloc.fast("), expectFast, `${opt}: @tz.alloc.fast selection`);
  }
  const cseProbe = join(work, "cse-probe.ll");
  writeFileSync(cseProbe, `${smallIr}
@cse_sink = global [3 x ptr] zeroinitializer
define void @cse_three(i64 %x) {
  %a = call ptr @tz.alloc.fast(i64 32)
  %b = call ptr @tz.alloc.fast(i64 32)
  %c = call ptr @tz.alloc.fast(i64 64)
  store i64 %x, ptr %a
  store i64 %x, ptr %b
  store i64 %x, ptr %c
  store ptr %a, ptr @cse_sink
  store ptr %b, ptr getelementptr inbounds (ptr, ptr @cse_sink, i64 1)
  store ptr %c, ptr getelementptr inbounds (ptr, ptr @cse_sink, i64 2)
  ret void
}
`);
  const cseOpt = execute(clang, ["-O3", "-Wno-override-module", "-S", "-emit-llvm", "-x", "ir", cseProbe, "-o", "-"]).stdout;
  const cseBody = cseOpt.match(/^define [^\n]*@cse_three\(.*?^}/ms)?.[0] ?? assert.fail("cse_three is missing");
  assert.equal((cseBody.match(/@llvm\.threadlocal\.address/g) ?? []).length, 1, `TLS lookup should be CSE'd to 1:\n${cseBody}`);
  assert.ok(!cseBody.includes("@tsuzuri_small_alloc("), `fast path should not call @tsuzuri_small_alloc directly:\n${cseBody}`);
  assert.ok(cseBody.includes("@tz.alloc.slow("), `cold fallback should call @tz.alloc.slow:\n${cseBody}`);

  // I. PR61: the drops of a moved value free null. That null never reaches the C library, whichever native heap is under
  // @tz.free, and every block of the system heap reaches it once. The probe counts the calls (macOS and Linux).
  const probeLibrary = buildFreeProbe(work);
  if (probeLibrary) {
    const movedHost = join(work, "moved-frees.c");
    writeFileSync(movedHost, `#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
int64_t tz_moved_total(int64_t);
int main(int argc, char **argv) { (void)argc; printf("%lld\\n", (long long)tz_moved_total(atoll(argv[1]))); return 0; }
`);
    for (const allocator of ["small", "system"]) for (const optimization of ["-O0", "-O3"]) {
      const label = `moved values, --allocator ${allocator} ${optimization}`, object = join(work, "moved-frees.o"), binary = join(work, "moved-frees");
      build(moved, ["--emit", "object", "--allocator", allocator, optimization], object);
      execute(clang, ["-std=c11", movedHost, object, ...threadFlags, ...mathFlags, "-o", binary]);
      const idle = countFrees(probeLibrary, binary, ["0"]), busy = countFrees(probeLibrary, binary, [String(movedRounds)]);
      assert.equal(busy.stdout.trim(), String(movedTotal), label);
      assert.equal(busy.null - idle.null, 0, `${label}: free(NULL) calls`);
      if (allocator === "system" && optimization === "-O0") assert.equal(busy.nonnull - idle.nonnull, movedBlocks, `${label}: blocks freed`);
    }
    console.log("small allocator: the drops of moved values do not call the C library's free");
  }
  console.log("small allocator: ok");
} finally {
  rmSync(work, { recursive: true, force: true });
}
