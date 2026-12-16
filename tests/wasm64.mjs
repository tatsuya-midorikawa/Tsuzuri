import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

// An empty module with one 64-bit memory.
if (!WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 5, 3, 1, 4, 0]))) {
  console.error("tests/wasm64.mjs needs memory64 (Node.js 24 or newer): npx --yes --package=node@24 node tests/wasm64.mjs target/release/tsuzuri");
  process.exit(1);
}

const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const wasmLd = process.env.TSUZURI_WASM_LD ?? "wasm-ld";
const MiB = 1024 * 1024, GiB = 1024 * MiB;
const directory = mkdtempSync(join(tmpdir(), "tsuzuri-wasm64-"));
// `tsuzuri test` starts `node` from PATH, which must also support memory64.
const env = { ...process.env, PATH: `${dirname(process.execPath)}${delimiter}${process.env.PATH}` };

function execute(program, args, success = true) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 120000, env });
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.error ?? ""}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const cli = (args) => execute(compiler, args);

// Independent of the compiler: flags and page limits of the module's own memory.
function definedMemory(bytes) {
  let position = 8;
  const leb = () => { let value = 0, shift = 0, byte; do { byte = bytes[position++]; value += (byte & 127) * 2 ** shift; shift += 7; } while (byte & 128); return value; };
  while (position < bytes.length) {
    const id = bytes[position++], size = leb(), end = position + size;
    if (id === 5) {
      assert.equal(leb(), 1);
      const flags = bytes[position++], minimum = leb();
      return { flags, minimum, maximum: flags & 1 ? leb() : null };
    }
    position = end;
  }
  return null;
}

function load(path) {
  const module = new WebAssembly.Module(readFileSync(path));
  assert.deepEqual(WebAssembly.Module.imports(module), []);
  return module;
}

// Each call gets a fresh instance, so the heap starts empty right after the stack and static data.
function checkLimit(module, limit, label) {
  for (const length of [32n * BigInt(MiB), BigInt(limit - 2 * MiB)]) {
    const api = new WebAssembly.Instance(module).exports;
    assert.equal(api.tz_bytes_length(length), length, `${label}: ${length}`);
    assert.ok(api.memory.buffer.byteLength <= limit, label);
  }
  assert.throws(() => new WebAssembly.Instance(module).exports.tz_bytes_length(BigInt(limit - MiB)), WebAssembly.RuntimeError, label);
}

const heapLines = (limit) => [
  `  %fits = icmp ule i64 %size, ${limit - 32}`,
  `  %within = icmp ule i64 %end, ${limit}`,
  `  %fits = icmp ule i64 %new_size, ${limit - 32}`,
];
const occurrences = (text, line) => text.split(`${line}\n`).length - 1;

// The 64-bit runtime heap alone, with the limit substituted independently of the compiler.
function checkHeapBoundaries(limit, optimization) {
  let heap = readFileSync(resolve("src/runtime/heap-wasm64.ll"), "utf8");
  for (const [before, after] of heapLines(16 * MiB).map((line, index) => [line, heapLines(limit)[index]])) {
    assert.equal(occurrences(heap, before), 1, before);
    heap = heap.replace(`${before}\n`, `${after}\n`);
  }
  assert.doesNotMatch(heap, /16777184|16777216/);
  const input = join(directory, `heap-${limit}.ll`);
  const object = join(directory, `heap-${limit}-${optimization}.o`), output = join(directory, `heap-${limit}-${optimization}.wasm`);
  writeFileSync(input, `declare void @llvm.trap()\n${heap}\ndefine ptr @allocate(i64 %size) {\n  %value = call ptr @tz.alloc(i64 %size)\n  ret ptr %value\n}\n`);
  execute(clang, ["--target=wasm64", `-O${optimization}`, "-Wno-override-module", "-c", input, "-o", object]);
  execute(wasmLd, ["-mwasm64", object, "--no-entry", "--export=allocate", "--export=__heap_base", "--export-memory", `--max-memory=${limit}`, "-o", output]);
  const module = load(output);
  const fresh = () => new WebAssembly.Instance(module).exports;
  const api = fresh();
  const base = (api.__heap_base.value + 15n) & -16n;
  assert.equal(api.allocate(BigInt(limit) - base - 16n), base + 16n);
  assert.equal(api.memory.buffer.byteLength, limit);
  assert.throws(() => api.allocate(1n), WebAssembly.RuntimeError);
  // The first request fails the size check; the second passes it but its block ends past the limit.
  assert.throws(() => fresh().allocate(BigInt(limit - 31)), WebAssembly.RuntimeError);
  assert.throws(() => fresh().allocate(BigInt(limit - 32)), WebAssembly.RuntimeError);
}

try {
  const root = resolve("tests/fixtures/wasm_memory");
  const hostAbi = resolve("tests/fixtures/host_abi");
  const overflowFixture = resolve("tests/fixtures/overflow_report");
  const overflowTest = join(directory, "overflow-test");
  mkdirSync(overflowTest, { recursive: true });
  writeFileSync(
    join(overflowTest, "Main.tz"),
    'def bump :: i8 -> i8 -> i8 = \\a b -> a + b\ntest "stays" = assert (bump 1i8 2i8 == 3i8)\ntest "wraps" = assert (bump 127i8 1i8 == -128i8)\n',
  );
  for (const optimization of [0, 3]) {
    const build = (name, source, ...options) => {
      const output = join(directory, `${name}-${optimization}.wasm`);
      cli(["build", source, "--target", "wasm64", `-O${optimization}`, "--no-cache", ...options, "-o", output]);
      return output;
    };
    const omitted = build("default", root);
    const explicit = build("explicit", root, "--wasm-max-memory", "16MiB", "--wasm-stack-size", "1MiB");
    assert.deepEqual(readFileSync(explicit), readFileSync(omitted));
    assert.deepEqual(readFileSync(build("default-again", root)), readFileSync(omitted));
    const defaults = definedMemory(readFileSync(omitted));
    // Flag 4 marks a 64-bit memory; flag 1 a declared maximum.
    assert.deepEqual({ flags: defaults.flags, maximum: defaults.maximum }, { flags: 5, maximum: 256 });
    const small = new WebAssembly.Instance(load(omitted)).exports;
    assert.equal(small.tz_bytes_length(1024n), 1024n);
    assert.throws(() => small.tz_bytes_length(32n * BigInt(MiB)), WebAssembly.RuntimeError);

    const large = build("large", root, "--wasm-max-memory", "64MiB");
    assert.deepEqual(definedMemory(readFileSync(large)), { flags: 5, minimum: defaults.minimum, maximum: 1024 });
    checkLimit(load(large), 64 * MiB, `wasm64 64 MiB O${optimization}`);
    const largest = build("largest", root, "--wasm-max-memory", "16GiB", "--wasm-stack-size", "4MiB");
    assert.deepEqual(definedMemory(readFileSync(largest)), { flags: 5, minimum: defaults.minimum + 48, maximum: 262144 });
    assert.equal(new WebAssembly.Instance(load(largest)).exports.tz_bytes_length(1024n), 1024n);

    const ir = join(directory, `limit-${optimization}.ll`);
    cli(["build", root, "--target", "wasm64", "--emit", "llvm", "--wasm-max-memory", "5GiB", `-O${optimization}`, "--no-cache", "-o", ir]);
    const text = readFileSync(ir, "utf8");
    for (const line of heapLines(5 * GiB)) assert.equal(occurrences(text, line), 1, line);
    assert.ok(text.includes("call i64 @llvm.wasm.memory.size.i64(i32 0)"));
    assert.ok(!text.includes("i32 @llvm.wasm.memory") && !text.includes("@tz.stack.check"));

    const object = join(directory, `object-${optimization}.o`), linked = join(directory, `object-${optimization}.wasm`);
    cli(["build", root, "--target", "wasm64", "--emit", "object", "--wasm-max-memory", "64MiB", `-O${optimization}`, "--no-cache", "-o", object]);
    execute(wasmLd, ["-mwasm64", "--no-entry", "--stack-first", "-z", "stack-size=1048576", "--max-memory=67108864", "--export=tz_bytes_length", object, "-o", linked]);
    checkLimit(load(linked), 64 * MiB, `wasm64 object O${optimization}`);

    for (const limit of [64 * MiB, 5 * GiB, 16 * GiB]) checkHeapBoundaries(limit, optimization);

    // Host ABI pointers are i64 (BigInt in JavaScript) and work above 4 GiB.
    for (const options of [[], ["--wasm-feature", "simd128"]]) {
      const api = new WebAssembly.Instance(load(build(`abi${options.length}`, hostAbi, "--wasm-max-memory", "8GiB", ...options))).exports;
      // Bumping the heap past 4 GiB writes only a block header, so the pages stay untouched.
      api.tsuzuri_alloc(BigInt(4 * GiB));
      const input = api.tsuzuri_alloc(32n), out = api.tsuzuri_alloc(16n);
      assert.ok(input > BigInt(4 * GiB) && out > BigInt(4 * GiB), `${input} ${out}`);
      new BigInt64Array(api.memory.buffer, Number(input), 3).set([1n, 2n, 3n]);
      assert.equal(api.tz_sum(input, 3n), 6n);
      api.tz_copy_values(out, input, 3n);
      const view = new DataView(api.memory.buffer);
      const pointer = view.getBigUint64(Number(out), true);
      assert.ok(pointer > BigInt(4 * GiB));
      assert.equal(view.getBigInt64(Number(out) + 8, true), 3n);
      assert.deepEqual([...new BigInt64Array(api.memory.buffer, Number(pointer), 3)], [1n, 2n, 3n]);
      api.tsuzuri_free(pointer);
      assert.throws(() => api.tz_sum(BigInt(api.memory.buffer.byteLength) - 8n, 2n), WebAssembly.RuntimeError);
    }

    const debug = build("debug", root, "-g", "--trap-info");
    assert.equal(new WebAssembly.Instance(load(debug)).exports.tz_bytes_length(1024n), 1024n);
    assert.ok(readFileSync(`${debug}.trap.json`, "utf8").length > 0);

    const overflowWasm = build("overflow", overflowFixture, "--overflow-report");
    const overflowTable = JSON.parse(readFileSync(`${overflowWasm}.overflow.json`, "utf8"));
    const overflowExports = new WebAssembly.Instance(load(overflowWasm)).exports;
    assert.equal(overflowExports.tsuzuri_overflow_count(), 8);
    assert.deepEqual(
      Array.from({ length: 8 }, (_, index) => overflowExports.tsuzuri_overflow_hit(index)),
      Array(8).fill(0),
    );
    assert.equal(overflowExports.tz_add32(2147483647, 1), -2147483648);
    assert.equal(overflowExports.tz_tail32(3), -1294967296);
    const wrappedSites = new Set(
      overflowTable.sites
        .filter((entry) => entry.operation === "add" && entry.type === "i32" && [1, 8].includes(entry.span.line))
        .map((entry) => entry.id),
    );
    assert.equal(wrappedSites.size, 2);
    assert.deepEqual(
      Array.from({ length: 8 }, (_, index) => overflowExports.tsuzuri_overflow_hit(index)),
      Array.from({ length: 8 }, (_, index) => (wrappedSites.has(index) ? 1 : 0)),
    );
    assert.equal(overflowExports.tsuzuri_overflow_hit(8), 0);
    assert.equal(overflowExports.tsuzuri_overflow_hit(-1), 0);

    const failing = execute(compiler, ["test", root, "--target", "wasm64", `-O${optimization}`], false);
    assert.equal(failing.status, 1, `${failing.stdout}\n${failing.stderr}`);
    assert.match(failing.stdout, /not ok 2 - Main allocates 32 MiB/);
    const passing = cli(["test", root, "--target", "wasm64", "--wasm-max-memory", "64MiB", `-O${optimization}`]);
    assert.match(passing.stdout, /2 passed; 0 failed; 0 ignored/);
    const wrappedTest = execute(compiler, ["test", overflowTest, "--target", "wasm64", `-O${optimization}`], false);
    assert.equal(wrappedTest.status, 1, `${wrappedTest.stdout}\n${wrappedTest.stderr}`);
    assert.match(
      wrappedTest.stdout,
      /ok 1 - Main stays\r?\nnot ok 2 - Main wraps\r?\n  failure: integer overflow wrapped at [^\r\n]*Main\.tz:1:40 \(i8 add\)/,
    );
    console.log(`WASM64 O${optimization}: 64-bit memory, 64 MiB to 16 GiB limits, IR, object, heap boundaries, host buffers above 4 GiB, debug, overflow hits and tests`);
  }

  const threads = execute(compiler, ["build", root, "--target", "wasm64", "--wasm-feature", "threads", "-o", join(directory, "threads.wasm")], false);
  assert.ok(threads.stderr.includes("error[E2000]: --wasm-feature threads requires wasm32 object or WASM output"), threads.stderr);
  console.log("WASM64: threads stay wasm32-only");

  // PM20: 64-bit headerless 4 KiB slabs reduce 100k 16 B footprint by >= 40%, reuse freed slabs, and support slab <-> large realloc (including > 4 GiB).
  const slabProj = join(directory, "slab64");
  mkdirSync(slabProj, { recursive: true });
  writeFileSync(
    join(slabProj, "Main.tz"),
    [
      "union List16 = Nil | Cons of i64 * List16",
      "",
      "export def echo :: string -> i64 = \\s -> s.length",
      "",
      "export def churn :: i64 -> i64 = \\n ->",
      "    let mut xs = Nil",
      "    for i in 1i64 ..= n do",
      "        xs = Cons (i, xs)",
      "    let mut total = 0i64",
      "    while (match ref xs with | Nil -> false | Cons _ -> true) do",
      "        match xs with",
      "        | Nil -> ()",
      "        | Cons (v, rest) ->",
      "            total = total + v",
      "            xs = rest",
      "    total",
      "",
      "export def grow_vec :: i64 -> i64 = \\n ->",
      "    let mut v: Vec<i64> = Vec.with_cap 1",
      "    for i in 1i64 ..= n do",
      "        v = Vec.push_owned i v",
      "    let mut s = 0i64",
      "    for i in 0i64 ..< Vec.len (ref v) do",
      "        s = s + v[i]",
      "    s",
      "",
    ].join("\n"),
  );
  for (const optimization of [0, 3]) {
    const out = join(directory, `slab64-${optimization}.wasm`);
    cli(["build", slabProj, "--target", "wasm64", `-O${optimization}`, "--wasm-stack-size", "64KiB", "--no-cache", "-o", out]);
    const inst = new WebAssembly.Instance(load(out)).exports;
    assert.equal(inst.tz_churn(100000n), 5000050000n);
    const bytesAfterFirst = inst.memory.buffer.byteLength;
    assert.ok(bytesAfterFirst <= 30 * 65536, `wasm64 O${optimization}: 100k 16 B objects took ${bytesAfterFirst} B (> 30 pages)`);
    assert.equal(inst.tz_churn(100000n), 5000050000n);
    assert.equal(inst.memory.buffer.byteLength, bytesAfterFirst, `wasm64 O${optimization}: freed slabs reused without growing memory`);
    assert.equal(inst.tz_grow_vec(200n), 20100n, `wasm64 O${optimization}: slab -> large Vec realloc preserves elements`);

    const highOut = join(directory, `slab64-high-${optimization}.wasm`);
    cli(["build", slabProj, "--target", "wasm64", `-O${optimization}`, "--wasm-max-memory", "8GiB", "--no-cache", "-o", highOut]);
    const highInst = new WebAssembly.Instance(load(highOut)).exports;
    highInst.tsuzuri_alloc(BigInt(4 * GiB));
    assert.equal(highInst.tz_churn(5000n), 12502500n);
    assert.equal(highInst.tz_grow_vec(200n), 20100n);
  }
  console.log("WASM64: PM20 4 KiB headerless slabs reduce 100k 16 B footprint >= 40%, reuse slabs, and resize above 4 GiB");

  // PM26: write-only wasm64 modules omit `tsuzuri_alloc`/`tsuzuri_free` exports while keeping
  // `memory`/`tsuzuri_main`, whereas `IO.gets` modules still export both allocator symbols.
  const pm26Write = join(directory, "pm26-write");
  const pm26Read = join(directory, "pm26-read");
  mkdirSync(pm26Write, { recursive: true });
  mkdirSync(pm26Read, { recursive: true });
  writeFileSync(join(pm26Write, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    do! IO.puts 5050i64\n    0\n");
  writeFileSync(join(pm26Read, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    let! line = IO.gets ()\n    do! IO.puts line\n    0\n");
  for (const optimization of [0, 3]) {
    const wOut = join(directory, `pm26-write-${optimization}.wasm`);
    cli(["build", pm26Write, "--target", "wasm64", `-O${optimization}`, "--no-cache", "-o", wOut]);
    const wExports = WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(wOut))).map(e => e.name).sort();
    assert.deepEqual(wExports, ["memory", "tsuzuri_main"], `wasm64 write-only O${optimization}: ${wExports}`);

    const rOut = join(directory, `pm26-read-${optimization}.wasm`);
    cli(["build", pm26Read, "--target", "wasm64", `-O${optimization}`, "--no-cache", "-o", rOut]);
    const rExports = WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(rOut))).map(e => e.name).sort();
    assert.ok(rExports.includes("tsuzuri_alloc") && rExports.includes("tsuzuri_free"), `wasm64 read O${optimization}: ${rExports}`);
  }
  console.log("WASM64: PM26 write-only allocator export omission passed");
} finally {
  rmSync(directory, { recursive: true, force: true });
}
