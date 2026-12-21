// F13: --allocator host|counting and --freestanding, end to end.
// Usage: node tests/allocator.mjs target/release/tsuzuri
import assert from "node:assert/strict";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target/debug/tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";

function execute(program, args, success = true) {
  const result = spawnSync(program, args, { cwd: root, encoding: "utf8", timeout: 180_000, maxBuffer: 16 * 1024 * 1024 });
  if (result.error) throw result.error;
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const cli = (args) => execute(compiler, args);
// Command-line errors end with status 2; errors found while building, with status 1.
function rejects(args, message, status = 2) {
  const result = execute(compiler, args, false);
  assert.equal(result.status, status, `${args.join(" ")}\n${result.stderr}`);
  assert.match(result.stderr, /error\[E2000\]/, args.join(" "));
  assert.ok(result.stderr.includes(message), `${args.join(" ")}\n${result.stderr}`);
}
const symbols = (object) => execute("nm", [object]).stdout;
const undefinedSymbols = (object) => execute("nm", ["-u", object]).stdout.split("\n").map((line) => line.trim().replace(/^U\s+/, "")).filter(Boolean);

const work = mkdtempSync(join(tmpdir(), "tsuzuri-allocator-"));
try {
  const abi = join(work, "abi");
  cpSync(join(root, "tests/fixtures/host_abi"), abi, { recursive: true });
  // Vec growth reaches @tz.realloc.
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

  // A. Rejected combinations.
  const hostOutput = "--allocator host requires object, LLVM IR, header, or WebAssembly output";
  rejects(["build", abi, "--allocator", "host", "-o", join(work, "x")], hostOutput);
  rejects(["build", abi, "--emit", "wgsl", "--allocator", "host", "-o", join(work, "x.wgsl")], hostOutput);
  rejects(["build", abi, "--emit", "object", "--allocator", "pool", "-o", join(work, "x.o")], "allocator must be 'system', 'host', 'counting', or 'small'");
  rejects(["build", abi, "--target", "wasm32", "--wasm-feature", "threads", "--allocator", "host", "-o", join(work, "x.wasm")], "--allocator host cannot be combined with --wasm-feature threads");
  rejects(["run", abi, "--allocator", "system"], "--allocator is only valid with build");
  rejects(["build", abi, "--emit", "wgsl", "--allocator", "counting", "-o", join(work, "x")], "--allocator counting requires executable, object, shared library, LLVM IR, header, or WebAssembly output");
  rejects(["build", abi, "--emit", "object", "--freestanding", "-o", join(work, "x.o")], "--freestanding requires --allocator host");
  rejects(["build", abi, "--target", "wasm32", "--allocator", "host", "--freestanding", "-o", join(work, "x.wasm")], "--freestanding requires a native target");

  // B. --allocator system is the default: the same IR, header, object symbols, and WASM.
  const same = (args, file) => {
    const plain = join(work, `plain-${file}`), system = join(work, `system-${file}`);
    cli(["build", abi, ...args, "--no-cache", "-o", plain]);
    cli(["build", abi, ...args, "--allocator", "system", "--no-cache", "-o", system]);
    return [plain, system];
  };
  for (const [args, file] of [[["--emit", "llvm"], "abi.ll"], [["--emit", "header"], "abi.h"]]) {
    const [plain, system] = same(args, file);
    assert.equal(readFileSync(system, "utf8"), readFileSync(plain, "utf8"), file);
  }
  for (const optimization of ["-O0", "-O3"]) {
    const [plain, system] = same(["--emit", "object", optimization], `abi${optimization}.o`);
    assert.equal(symbols(system), symbols(plain), `object symbols ${optimization}`);
    const [plainWasm, systemWasm] = same(["--target", "wasm32", optimization], `abi${optimization}.wasm`);
    assert.deepEqual(readFileSync(systemWasm), readFileSync(plainWasm), `wasm ${optimization}`);
    assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(systemWasm))), []);
  }

  // C. The host allocator's IR: deterministic, declared once, without the C library's allocator.
  const hostIr = join(work, "host.ll"), hostAgain = join(work, "host-again.ll");
  cli(["build", abi, "--emit", "llvm", "--allocator", "host", "-o", hostIr]);
  cli(["build", abi, "--emit", "llvm", "--allocator", "host", "-o", hostAgain]);
  const hostText = readFileSync(hostIr, "utf8");
  assert.equal(hostText, readFileSync(hostAgain, "utf8"));
  const declarations = hostText.match(/^declare .*$/gm);
  const declaredNames = declarations.map((line) => line.match(/@([^\s(]+)\(/)[1]);
  assert.equal(new Set(declaredNames).size, declaredNames.length);
  for (const declaration of ["declare ptr @tsuzuri_host_alloc(i64, i64)", "declare void @tsuzuri_host_free(ptr, i64, i64)", "declare ptr @tsuzuri_host_realloc(ptr, i64, i64, i64)"]) {
    assert.ok(hostText.includes(declaration), declaration);
  }
  assert.ok(!/@(malloc|free|realloc)\(/.test(hostText));

  // D. The header's prototypes compile as C and C++ (inside extern "C").
  const header = join(work, "lib.h");
  cli(["build", abi, "--emit", "header", "--allocator", "host", "-o", header]);
  for (const prototype of ["void *tsuzuri_host_alloc(uint64_t size, uint64_t align);", "void tsuzuri_host_free(void *ptr, uint64_t size, uint64_t align);", "void *tsuzuri_host_realloc(void *ptr, uint64_t old_size, uint64_t new_size, uint64_t align);"]) {
    assert.ok(readFileSync(header, "utf8").includes(prototype), prototype);
  }
  const include = join(work, "include.c");
  writeFileSync(include, '#include "lib.h"\nvoid *(*pick)(uint64_t, uint64_t) = tsuzuri_host_alloc;\n');
  execute(clang, ["-fsyntax-only", "-std=c11", `-I${work}`, include]);
  execute(clang, ["-fsyntax-only", "-x", "c++", "-std=c++17", `-I${work}`, include]);

  // E-G. Native objects with the C host of tests/allocator_host.c: counts, sizes, boundaries, failures.
  const runHost = (object, label) => {
    const binary = join(work, `${label}-host`);
    execute(clang, ["-std=c11", "-O1", `-I${work}`, join(root, "tests/allocator_host.c"), object, "-lm", "-o", binary]);
    const output = execute(binary, []).stdout.trim();
    const match = /^allocations=(\d+) frees=(\d+) live=0$/.exec(output);
    assert.ok(match && match[1] === match[2] && Number(match[1]) > 1024, `${label}: ${output}`);
    for (const failure of ["oom", "misaligned"]) {
      const result = execute(binary, [failure], false);
      assert.ok(result.status !== 0 || result.signal, `${label}: ${failure} must trap`);
    }
    return output;
  };
  for (const optimization of ["-O0", "-O3"]) {
    const object = join(work, `host${optimization}.o`);
    cli(["build", abi, "--emit", "object", "--allocator", "host", optimization, "--no-cache", "-o", object]);
    const table = symbols(object);
    for (const name of ["tsuzuri_host_alloc", "tsuzuri_host_free"]) {
      assert.match(table, new RegExp(`\\bU _?${name}\\b`), `${name} stays undefined`);
    }
    assert.ok(!/\b_?malloc\b/.test(table), "no malloc");
    runHost(object, `host${optimization}`);
  }

  // Phase 2: --allocator counting on native objects.
  const growHeader = join(work, "grow.h");
  cli(["build", library, "--emit", "header", "--allocator", "counting", "-o", growHeader]);
  assert.ok(readFileSync(growHeader, "utf8").includes("void tsuzuri_alloc_stats(tsuzuri_allocation_stats *stats);"));
  const countingHost = join(work, "counting.c");
  writeFileSync(countingHost, `#include <assert.h>
#include <stdio.h>
#include "grow.h"
int main(void) {
    tsuzuri_allocation_stats stats;
    tsuzuri_alloc_stats(&stats);
    assert(stats.allocations == 0 && stats.frees == 0 && stats.live_bytes == 0 && stats.peak_bytes == 0);
    assert(tz_grow(100) == 5050);
    tsuzuri_alloc_stats(&stats);
    assert(stats.allocations > 0 && stats.allocations == stats.frees && stats.live_bytes == 0);
    assert(stats.peak_bytes >= 800);
    uint64_t peak = stats.peak_bytes;
    assert(tz_grow(10) == 55);
    tsuzuri_alloc_stats(&stats);
    assert(stats.peak_bytes == peak && stats.live_bytes == 0);
    printf("allocations=%llu peak=%llu\\n", (unsigned long long)stats.allocations, (unsigned long long)stats.peak_bytes);
    return 0;
}
`);
  for (const optimization of ["-O0", "-O3"]) {
    const object = join(work, `counting${optimization}.o`);
    cli(["build", library, "--emit", "object", "--allocator", "counting", optimization, "--no-cache", "-o", object]);
    assert.match(symbols(object), /\bT _?tsuzuri_alloc_stats\b/);
    const binary = join(work, `counting${optimization}`);
    execute(clang, ["-std=c11", `-I${work}`, countingHost, object, "-lm", "-o", binary]);
    assert.match(execute(binary, []).stdout, /^allocations=\d+ peak=\d+\n$/);
  }

  // Phase 2: --allocator counting and --allocator host on WebAssembly.
  for (const optimization of ["-O0", "-O3"]) {
    // C08: Parallel.for_each_chunk runs at most 1,024 jobs, so one-element chunks of 100,000 values
    // (800,000 bytes) copy a callback chosen at run time 1,024 times, not once per chunk.
    const slices = join(work, `slices${optimization}.wasm`);
    cli(["build", join(root, "tests/fixtures/mutable_slices"), "--target", "wasm32", "--allocator", "counting", optimization, "--no-cache", "-o", slices]);
    const chunked = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(slices))).exports;
    const stats = chunked.tsuzuri_alloc(32n);
    assert.equal(chunked.tz_parallel_dynamic(100000n, 1n), 4999950000n + 100000n * 1000001n);
    chunked.tsuzuri_alloc_stats(stats);
    const [, , chunkedLive, chunkedPeak] = new BigUint64Array(chunked.memory.buffer, stats, 4);
    assert.ok(chunkedLive === 32n && chunkedPeak < 1000000n, `for_each_chunk ${optimization}: live ${chunkedLive} peak ${chunkedPeak}`);

    const counted = join(work, `counting${optimization}.wasm`);
    cli(["build", library, "--target", "wasm32", "--allocator", "counting", optimization, "--no-cache", "-o", counted]);
    const countedModule = new WebAssembly.Module(readFileSync(counted));
    assert.deepEqual(WebAssembly.Module.imports(countedModule), []);
    const api = new WebAssembly.Instance(countedModule).exports;
    const scratch = api.tsuzuri_alloc(32n);
    const read = () => {
      api.tsuzuri_alloc_stats(scratch);
      return [...new BigUint64Array(api.memory.buffer, scratch, 4)];
    };
    // The scratch buffer is itself one live allocation of 32 bytes.
    const [allocations, frees, live] = read();
    assert.deepEqual([allocations, frees, live], [1n, 0n, 32n]);
    assert.equal(api.tz_grow(100n), 5050n);
    const [after, freed, still, peak] = read();
    assert.ok(after > allocations && after - allocations === freed - frees && still === 32n && peak >= 832n, `${after} ${freed} ${still} ${peak}`);
    api.tsuzuri_free(scratch);

    const hosted = join(work, `host${optimization}.wasm`);
    cli(["build", library, "--target", "wasm32", "--allocator", "host", optimization, "--no-cache", "-o", hosted]);
    const hostedModule = new WebAssembly.Module(readFileSync(hosted));
    const imports = WebAssembly.Module.imports(hostedModule).map(({ module, name }) => `${module}.${name}`).sort();
    assert.deepEqual(imports, ["tsuzuri_heap.alloc", "tsuzuri_heap.free", "tsuzuri_heap.realloc"]);
    // A bump allocator above __heap_base that checks every size it is given back.
    let instance, next = 0, live2 = 0n, calls = { alloc: 0, free: 0, realloc: 0 };
    const blocks = new Map();
    const allocate = (size) => {
      const memory = instance.exports.memory;
      if (next === 0) next = (instance.exports.__heap_base.value + 15) & ~15;
      const address = next;
      next += Number((size + 15n) & ~15n);
      if (next > memory.buffer.byteLength) memory.grow(Math.ceil((next - memory.buffer.byteLength) / 65536));
      blocks.set(address, size);
      live2 += size;
      return address;
    };
    const release = (address, size) => {
      assert.equal(blocks.get(address), size);
      blocks.delete(address);
      live2 -= size;
    };
    instance = new WebAssembly.Instance(hostedModule, { tsuzuri_heap: {
      alloc(size, align) { assert.equal(align, 16n); assert.ok(size >= 16n); calls.alloc++; return allocate(size); },
      free(address, size, align) { assert.equal(align, 16n); calls.free++; release(address, size); },
      realloc(address, oldSize, newSize, align) {
        assert.equal(align, 16n);
        calls.realloc++;
        const moved = allocate(newSize);
        const bytes = new Uint8Array(instance.exports.memory.buffer);
        bytes.copyWithin(moved, address, address + Number(oldSize < newSize ? oldSize : newSize));
        release(address, oldSize);
        return moved;
      },
    } });
    assert.equal(instance.exports.tz_grow(100n), 5050n);
    assert.ok(calls.alloc > 0 && calls.realloc > 0 && calls.alloc === calls.free && live2 === 0n, JSON.stringify(calls));
  }

  // Phase 3: --freestanding objects reference no C library function.
  for (const optimization of ["-O0", "-O3"]) {
    const object = join(work, `free${optimization}.o`);
    cli(["build", abi, "--emit", "object", "--allocator", "host", "--freestanding", optimization, "--no-cache", "-o", object]);
    // Freestanding C still provides memcpy, memmove, memset, and memcmp (which LLVM may call as bcmp on Linux, PR12);
    // the rest is the host's.
    const allowed = /^_?(tsuzuri_host_(alloc|free|realloc)|memcpy|memmove|memset|memcmp|bcmp|bzero|__bzero)$/;
    const unexpected = undefinedSymbols(object).filter((name) => !allowed.test(name));
    assert.deepEqual(unexpected, [], `freestanding ${optimization} undefined symbols`);
    assert.equal(runHost(object, `free${optimization}`).split(" ")[0], runHost(join(work, `host${optimization}.o`), `again${optimization}`).split(" ")[0]);
  }
  // The header of a freestanding build is the ordinary host-allocator header.
  cli(["build", abi, "--emit", "header", "--allocator", "host", "--freestanding", "-o", join(work, "free.h")]);
  assert.equal(readFileSync(join(work, "free.h"), "utf8"), readFileSync(header, "utf8"));
  const freestanding = (name, source, message) => {
    const project = join(work, name);
    mkdirSync(project);
    writeFileSync(join(project, "Main.tz"), source);
    // A header holds no IR, so it is checked against the IR the object would hold.
    for (const [emit, extension] of [["object", "o"], ["llvm", "ll"], ["header", "h"]]) {
      rejects(["build", project, "--emit", emit, "--allocator", "host", "--freestanding", "-o", join(work, `${name}.${extension}`)], message, 1);
    }
  };
  freestanding("io", "IO { do! IO.puts 42 }\n", "--freestanding cannot use the standard IO");
  freestanding("parallel", "export def total :: i64 -> i64\nfn total count =\n    let results = Parallel.init 4 (\\index -> index * count)\n    Array.sum (ref results)\n", "--freestanding cannot use tzroutine");
  freestanding("debug", "export def traced :: i64 -> i64\nfn traced value = Debug.trace value\n", "--freestanding cannot use Debug output");

  // PR13: zero-initialized (`Array.zero_create` / `new [T](n, \_ -> 0)`) and uniform-byte arrays
  // across counting (native & WASM), small, and host allocators, including `-0.0` and `n <= 0`.
  const zeroDir = join(work, "zero_init");
  mkdirSync(zeroDir);
  writeFileSync(join(zeroDir, "Zero.tz"), `
record Pair { a: i32u, b: i32u } deriving (Default)

export def check_zero :: i64 -> i64
fn check_zero n =
    let b: [ubyte] = Array.zero_create n
    let p: [Pair] = Array.zero_create n
    let ff = new [ubyte](n, \\_ -> 0xFFubyte)
    let tr = new [bool](n, \\_ -> true)
    let nz = new [f64](4, \\_ -> -0.0)
    let neg_inf = if (1.0 / nz[0]) < 0.0 then 1 else 0
    if n == 0 then b.length + p.length + ff.length + tr.length + neg_inf
    else (b[0] as i64) + (b[n - 1] as i64) + (p[n - 1].a as i64) + (ff[0] as i64) + (ff[n - 1] as i64) + (if tr[n - 1] then 1 else 0) + neg_inf

export def neg_len :: i64 -> i64
fn neg_len n =
    let xs: [ubyte] = Array.zero_create n
    xs.length
`);
  const zeroSrc = join(zeroDir, "Zero.tz");
  const zeroHeader = join(work, "zero.h");
  cli(["build", zeroSrc, "--emit", "header", "--allocator", "counting", "-o", zeroHeader]);
  const zeroHost = join(work, "zero_counting.c");
  writeFileSync(zeroHost, `#include <assert.h>
#include "zero.h"
int main(void) {
    tsuzuri_allocation_stats stats;
    tsuzuri_alloc_stats(&stats);
    assert(stats.allocations == 0 && stats.live_bytes == 0);
    assert(tz_check_zero(0) == 1);
    assert(tz_check_zero(128) == 512);
    assert(tz_check_zero(2048) == 512);
    tsuzuri_alloc_stats(&stats);
    assert(stats.allocations > 0 && stats.allocations == stats.frees && stats.live_bytes == 0);
    assert(stats.peak_bytes >= 2048 * 8);
    return 0;
}
`);
  for (const optimization of ["-O0", "-O3"]) {
    const obj = join(work, `zero-counting${optimization}.o`);
    cli(["build", zeroSrc, "--emit", "object", "--allocator", "counting", optimization, "--no-cache", "-o", obj]);
    const bin = join(work, `zero-counting${optimization}`);
    execute(clang, ["-std=c11", `-I${work}`, zeroHost, obj, "-lm", "-o", bin]);
    execute(bin, []);

    // Small allocator: exercises both <=512B slab+memset and >512B calloc paths.
    const smallObj = join(work, `zero-small${optimization}.o`);
    const smallHeader = join(work, `zero-small${optimization}.h`);
    cli(["build", zeroSrc, "--emit", "header", "--allocator", "small", "-o", smallHeader]);
    cli(["build", zeroSrc, "--emit", "object", "--allocator", "small", optimization, "--no-cache", "-o", smallObj]);
    const smallHost = join(work, `zero_small${optimization}.c`);
    writeFileSync(smallHost, `#include <assert.h>
#include "zero-small${optimization}.h"
int main(int argc, char **argv) {
    if (argc > 1) return (int)tz_neg_len(-1);
    assert(tz_check_zero(0) == 1);
    assert(tz_check_zero(64) == 512);
    assert(tz_check_zero(2048) == 512);
    return 0;
}
`);
    const smallBin = join(work, `zero-small${optimization}`);
    execute(clang, ["-std=c11", `-I${work}`, smallHost, smallObj, "-lm", "-o", smallBin]);
    execute(smallBin, []);
    const trapped = execute(smallBin, ["trap"], false);
    assert.ok(trapped.status !== 0 || trapped.signal, `negative length must trap (${optimization})`);

    // WebAssembly counting: exact allocation stats, zero imports, negative length traps.
    const zeroWasm = join(work, `zero-counting${optimization}.wasm`);
    cli(["build", zeroSrc, "--target", "wasm32", "--allocator", "counting", optimization, "--no-cache", "-o", zeroWasm]);
    const zeroMod = new WebAssembly.Module(readFileSync(zeroWasm));
    assert.deepEqual(WebAssembly.Module.imports(zeroMod), []);
    const zapi = new WebAssembly.Instance(zeroMod).exports;
    assert.equal(zapi.tz_check_zero(0n), 1n);
    assert.equal(zapi.tz_check_zero(128n), 512n);
    assert.equal(zapi.tz_check_zero(2048n), 512n);
    assert.throws(() => zapi.tz_neg_len(-1n));
    const zbuf = zapi.tsuzuri_alloc(32n);
    zapi.tsuzuri_alloc_stats(zbuf);
    const [zallocs, zfrees, zlive, zpeak] = new BigUint64Array(zapi.memory.buffer, zbuf, 4);
    assert.ok(zallocs > 1n && zallocs - 1n === zfrees && zlive === 32n && zpeak >= 16384n, `${zallocs} ${zfrees} ${zlive} ${zpeak}`);
    zapi.tsuzuri_free(zbuf);
  }

  // GA28: a Mach-O target moves a block of 1 MiB or more in @tz.realloc by allocating, copying and freeing. A Vec<i64> grows
  // to just below, at and just above 1 MiB (131,072 elements) and to 16 MiB and keeps every element, also after Vec.set_cap
  // shrinks its buffer to its length (a move too). The capacities follow the rule of Vec (4, then twice), and --allocator
  // counting counts 1 allocation, one resize per doubling (and one for a shrink that changes the capacity) and 1 free, with
  // the requested bytes of those sizes. Every host gives the same answers.
  const growth = `def expected :: i64 -> i64 = \\index -> index * 7 + 3

def grown :: own i64 -> Vec<i64> = \\length ->
    let mut values: Vec<i64> = Vec.empty()
    for index in 0 ..< length do Vec.push_mut (expected index) (ref mut values)
    values

def wrong :: ref Vec<i64> -> i64 = \\values ->
    let mut count = 0
    for index in 0 ..< Vec.len values do
        count = count + (if values[index] == expected index then 0 else 1)
    count
`;
  const lengths = [131071, 131072, 131073, 2097152];
  const capacityOf = (length) => {
    let capacity = 4;
    while (capacity < length) capacity *= 2;
    return capacity;
  };
  const valuesDir = join(work, "large_values");
  mkdirSync(valuesDir);
  writeFileSync(join(valuesDir, "Main.tz"), `${growth}
def check :: own i64 -> string = \\length ->
    let values = grown length
    let capacity = Vec.cap (ref values)
    let kept = wrong (ref values)
    let trimmed = Vec.set_cap length values
    str length + " " + str capacity + " " + str kept + " " + str (Vec.cap (ref trimmed)) + " " + str (wrong (ref trimmed))

def main :: unit -> i32 = \\() ->
${lengths.map((length) => `    do! IO.puts (check ${length})`).join("\n")}
    0
`);
  const countsDir = join(work, "large_counts");
  mkdirSync(countsDir);
  writeFileSync(join(countsDir, "Main.tz"), `${growth}
def events :: Alloc.Stats -> string = \\used ->
    str used.allocs + " " + str used.reallocs + " " + str used.frees + " " + str used.bytes

def grow_only :: own i64 -> i64 = \\length ->
    let values = grown length
    wrong (ref values)

def trim :: own i64 -> i64 = \\length ->
    let values = Vec.set_cap length (grown length)
    wrong (ref values)

def check :: own i64 -> string = \\length ->
    let start = Alloc.snapshot ()
    let kept = grow_only length
    let growing = Alloc.since start
    let again = Alloc.snapshot ()
    let moved = trim length
    let shrinking = Alloc.since again
    str length + " " + str kept + " " + events growing + " " + str moved + " " + events shrinking

def main :: unit -> i32 = \\() ->
${lengths.map((length) => `    do! IO.puts (check ${length})`).join("\n")}
    0
`);
  const expectedValues = lengths.map((length) => `${length} ${capacityOf(length)} 0 ${length} 0`).join("\n");
  const expectedCounts = lengths.map((length) => {
    const capacity = capacityOf(length), doublings = Math.log2(capacity / 4), shrinks = length < capacity ? 1 : 0;
    const bytes = 16 * capacity - 32; // 32 + 64 + ... + 8 * capacity
    return `${length} 0 1 ${doublings} 1 ${bytes} 0 1 ${doublings + shrinks} 1 ${bytes + shrinks * 8 * length}`;
  }).join("\n");
  for (const optimization of ["-O0", "-O3"]) {
    for (const allocator of ["small", "system"]) {
      const binary = join(work, `large-values-${allocator}${optimization}`);
      cli(["build", valuesDir, "--allocator", allocator, optimization, "--no-cache", "-o", binary]);
      assert.equal(execute(binary, []).stdout.trim(), expectedValues, `values ${allocator} ${optimization}`);
    }
    const counted = join(work, `large-counts${optimization}`);
    cli(["build", countsDir, "--allocator", "counting", optimization, "--no-cache", "-o", counted]);
    assert.equal(execute(counted, []).stdout.trim(), expectedCounts, `counts ${optimization}`);
  }

  // GA28: the C library of macOS keeps the pages of a large block that realloc grew in place to about twice its size after
  // free and never reuses them, so before the change each of these cycles kept the blocks that its Vec outgrew: the peak
  // footprint of 25 cycles was 4.5 times that of 5 cycles (197.5 MiB and 44.3 MiB). A bound on memory, not on time.
  if (process.platform === "darwin") {
    const cyclesDir = join(work, "cycles");
    mkdirSync(cyclesDir);
    writeFileSync(join(cyclesDir, "Main.tz"), `def grow :: own i64 -> i64 = \\count ->
    let mut v = Vec.empty()
    for i in 0 ..< count do Vec.push_mut i (ref mut v)
    Vec.len (ref v)

def main :: unit -> i32 = \\() ->
    let! args_res = Env.args ()
    match args_res with
    | Result.Error _ -> 2
    | Result.Ok args ->
        let cycles: Maybe<i64> = Parse.parse (ref args[0])
        let count: Maybe<i64> = Parse.parse (ref args[1])
        let mut total = 0
        for _ in 0 ..< Maybe.get cycles do total = total + grow (Maybe.get count)
        do! IO.puts total
        0
`);
    for (const allocator of ["small", "system"]) {
      const binary = join(work, `cycles-${allocator}`);
      cli(["build", cyclesDir, "-O3", "--no-kg", "--allocator", allocator, "--no-cache", "-o", binary]);
      const footprint = (cycles) => {
        const result = execute("/usr/bin/time", ["-l", binary, String(cycles), "1000000"]);
        assert.equal(result.stdout.trim(), String(cycles * 1000000));
        const match = /(\d+)\s+peak memory footprint/.exec(result.stderr);
        assert.ok(match, result.stderr);
        return Number(match[1]);
      };
      const five = footprint(5), twentyFive = footprint(25);
      assert.ok(twentyFive < 2 * five, `${allocator}: peak memory footprint ${twentyFive} B after 25 cycles, ${five} B after 5`);
      console.log(`allocator darwin footprint (${allocator}): 5 cycles=${five} B, 25 cycles=${twentyFive} B`);
    }
  }
  console.log("allocator: ok");
} finally {
  rmSync(work, { recursive: true, force: true });
}
