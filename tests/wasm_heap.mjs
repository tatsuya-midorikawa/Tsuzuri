import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

// The WASM heap runtime alone: src/runtime/heap-wasm.ll (wasm32) and heap-wasm64.ll (wasm64) are
// compiled with three wrappers and no compiler build, so the reference values below come from the
// design of the heap (16-byte header, capacity = request + 16 rounded up to 16) and from arithmetic,
// never from what a build prints.
//   node tests/wasm_heap.mjs [wasm32|wasm64|both]     (wasm64 needs Node.js 24 or newer)
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const wasmLd = process.env.TSUZURI_WASM_LD ?? "wasm-ld";
export const LIMIT = 16 * 1024 * 1024;
export const MAX_REQUEST = LIMIT - 32;

const WRAPPERS = `
define ptr @allocate(i64 %size) { %value = call ptr @tz.alloc(i64 %size) ret ptr %value }
define ptr @resize(ptr %old, i64 %previous, i64 %size) { %value = call ptr @tz.realloc(ptr %old, i64 %previous, i64 %size) ret ptr %value }
define void @release(ptr %value) { call void @tz.free(ptr %value) ret void }
`;

// Reads of the heap's own globals, so that the invariants of the design can be checked from outside, and a
// flush of the blocks that are only cached (the internal @tz.heap.flush).
const probes = (target) => {
  const t = target === "wasm32" ? "i32" : "i64";
  return `
define ${t} @probe_end() { %value = load ${t}, ptr @tz.heap.end ret ${t} %value }
define ${t} @probe_free() { %value = load ${t}, ptr @tz.heap.free ret ${t} %value }
define ${t} @probe_mask() { %value = load ${t}, ptr @tz.heap.smallmask ret ${t} %value }
define ${t} @probe_small(${t} %index) {
  %slot = getelementptr [32 x ${t}], ptr @tz.heap.small, ${t} 0, ${t} %index
  %value = load ${t}, ptr %slot
  ret ${t} %value
}
define ${t} @probe_fastmask() { %value = load ${t}, ptr @tz.heap.fastmask ret ${t} %value }
define ${t} @probe_fast(${t} %index) {
  %slot = getelementptr [32 x ${t}], ptr @tz.heap.fast, ${t} 0, ${t} %index
  %value = load ${t}, ptr %slot
  ret ${t} %value
}
define void @probe_flush() { call void @tz.heap.flush() ret void }
define ${t} @probe_largest() { %value = load ${t}, ptr @tz.heap.largest ret ${t} %value }
`;
};
const probeExports = ["probe_end", "probe_free", "probe_mask", "probe_small", "probe_fastmask", "probe_fast", "probe_flush", "probe_largest"];

// An empty module with one 64-bit memory.
export const memory64Supported = () => WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 5, 3, 1, 4, 0]));

function execute(program, args) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 180_000 });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
}

// The live-bytes function of the threads heap (heap-wasm-threads.ll), which tests/wasm_threads.mjs asserts on real workers,
// compiled with the heap and a lock that does nothing: the walk is checked against the blocks that the walker finds.
function threadsLiveBytes() {
  const text = readFileSync(join(root, "src/runtime/heap-wasm-threads.ll"), "utf8");
  const start = text.indexOf("define i64 @tsuzuri_thread_heap_live_bytes()");
  assert.ok(start >= 0, "the live-bytes function is in heap-wasm-threads.ll");
  const end = text.indexOf("\n}\n", start) + 3;
  return `define void @tsuzuri_threads_heap_lock() { ret void }\ndefine void @tsuzuri_threads_heap_unlock() { ret void }\n${text.slice(start, end)}`;
}

// Compiles the heap of `target` with the wrappers (and `extra` IR that may read the heap's own
// globals) and links a module that exports allocate, resize, release, __heap_base and memory.
export function buildHeap({ target = "wasm32", optimization = 3, directory, extra = "", exports = [], bulkMemory = true }) {
  const heap = readFileSync(join(root, "src/runtime", target === "wasm64" ? "heap-wasm64.ll" : "heap-wasm.ll"), "utf8");
  const stem = join(directory, `heap-${target}-${optimization}`);
  const threads = target === "wasm32" ? threadsLiveBytes() : "";
  if (threads) exports = [...exports, "tsuzuri_thread_heap_live_bytes"];
  writeFileSync(`${stem}.ll`, `declare void @llvm.trap()\n${heap}\n${WRAPPERS}\n${probes(target)}\n${threads}\n${extra}`);
  execute(clang, [`--target=${target}`, `-O${optimization}`, ...(bulkMemory ? ["-mbulk-memory"] : []), "-Wno-override-module", "-c", `${stem}.ll`, "-o", `${stem}.o`]);
  execute(wasmLd, [
    ...(target === "wasm64" ? ["-mwasm64"] : []), `${stem}.o`, "--no-entry", "--export=allocate", "--export=resize", "--export=release",
    "--export=__heap_base", "--export-memory", `--max-memory=${LIMIT}`, ...[...probeExports, ...exports].map((name) => `--export=${name}`), "-o", `${stem}.wasm`,
  ]);
  return new WebAssembly.Module(readFileSync(`${stem}.wasm`));
}

// A fresh instance whose addresses are Numbers for both targets (a heap of at most 16 MiB).
export function instantiate(module, target) {
  const exports = new WebAssembly.Instance(module).exports;
  const wide = target === "wasm64";
  const pointer = (value) => (wide ? BigInt(value) : value);
  const number = (value) => (wide ? Number(value) : value >>> 0);
  const base = number(exports.__heap_base.value);
  const api = {
    exports,
    target,
    word: wide ? 8 : 4,
    memory: exports.memory,
    // The first block starts at __heap_base rounded up to 16; its payload follows the 16-byte header.
    firstPayload: ((base + 15) & ~15) + 16,
    bytes: () => new Uint8Array(exports.memory.buffer),
    allocate: (size) => number(exports.allocate(BigInt(size))),
    resize: (old, previous, size) => number(exports.resize(pointer(old), BigInt(previous), BigInt(size))),
    release: (address) => exports.release(pointer(address)),
    probe: (name, ...argument) => number(exports[name](...argument.map(pointer))),
    // Releases the blocks that were only cached for real, as the heap does before it grows.
    flush: () => exports.probe_flush(),
    // The design's invariants, from the blocks themselves.
    check: () => inspectHeap(api),
  };
  return api;
}

// The blocks of the heap from its start to its end, with every invariant of the design checked:
// capacities are multiples of 16 and at least 32 and tile the heap exactly; a free block's footer
// holds its capacity; PREV_FREE is set exactly when the block before is free; no two free blocks
// touch; the last block is not free; every free block is in exactly one list with correct prev
// links: the list of its capacity when that is 32 to 528 (and the mask has a bit for every list that
// is not empty), otherwise the large list, which is in address order; every cached block is a block
// in use of the capacity of its list, in one list only (the fast mask may have bits of empty lists).
// Returns the block addresses (headers, not payloads) of each list, head first; a block in a fast
// list has `cached: true`.
export function inspectHeap(api) {
  const word = api.word;
  const view = new DataView(api.memory.buffer);
  const read = (address) => (word === 8 ? Number(view.getBigUint64(address, true)) : view.getUint32(address, true));
  const start = api.firstPayload - 16;
  const end = api.probe("probe_end");
  assert.ok(end >= start, "the end is not below the start");
  const blocks = [];
  let previousFree = false;
  for (let address = start; address < end;) {
    const flags = read(address);
    const size = flags - (flags % 16);
    const free = (flags & 1) !== 0, behind = (flags & 2) !== 0;
    assert.ok(size >= 32 && address + size <= end, `block ${address}: capacity ${size} inside the heap`);
    assert.equal(behind, previousFree, `block ${address}: PREV_FREE`);
    if (free) {
      assert.ok(!previousFree, `block ${address}: two free blocks touch`);
      assert.equal(read(address + size - word), size, `block ${address}: footer`);
    }
    blocks.push({ address, size, free });
    previousFree = free;
    address += size;
  }
  assert.equal(blocks.reduce((sum, block) => sum + block.size, 0), end - start, "blocks tile the heap");
  assert.ok(blocks.length === 0 || !blocks[blocks.length - 1].free, "the last block is not free");
  const byAddress = new Map(blocks.map((block) => [block.address, block]));
  const listed = new Set();
  const walk = (head, label, accept) => {
    const nodes = [];
    for (let node = head, previous = 0; node !== 0; previous = node, node = read(node + word)) {
      const block = byAddress.get(node);
      assert.ok(block?.free, `${label}: ${node} is a free block`);
      assert.ok(accept(block), `${label}: ${node} has capacity ${block.size}`);
      assert.equal(read(node + 2 * word), previous, `${label}: block ${node} prev link`);
      assert.ok(!listed.has(node), `${label}: block ${node} is in one list`);
      listed.add(node);
      nodes.push(node);
      assert.ok(nodes.length <= blocks.length, `${label} ends`);
    }
    return nodes;
  };
  const mask = api.probe("probe_mask");
  const small = Array.from({ length: 32 }, (_, index) => {
    const head = api.probe("probe_small", index);
    assert.equal((mask >>> index) & 1, head === 0 ? 0 : 1, `mask bit ${index}`);
    return walk(head, `small[${index}]`, (block) => block.size === (index + 2) * 16);
  });
  const large = walk(api.probe("probe_free"), "large", (block) => block.size > 528);
  assert.deepEqual(large, [...large].sort((a, b) => a - b), "the large list is in address order");
  assert.equal(listed.size, blocks.filter((block) => block.free).length, "every free block is in a list");
  const fastMask = api.probe("probe_fastmask");
  const fast = Array.from({ length: 32 }, (_, index) => {
    const head = api.probe("probe_fast", index);
    if (head !== 0) assert.equal((fastMask >>> index) & 1, 1, `fast mask bit ${index}`);
    const nodes = [];
    for (let node = head; node !== 0; node = read(node + 16)) {
      const block = byAddress.get(node);
      assert.ok(block && !block.free, `fast[${index}]: ${node} is a block in use`);
      assert.equal(block.size, (index + 2) * 16, `fast[${index}]: ${node} has capacity ${block.size}`);
      assert.ok(!listed.has(node), `fast[${index}]: block ${node} is in one list`);
      listed.add(node);
      block.cached = true;
      nodes.push(node);
      assert.ok(nodes.length <= blocks.length, `fast[${index}] ends`);
    }
    return nodes;
  });
  // The threads heap counts the bytes in use as the heap less every free and every cached block.
  if (api.exports.tsuzuri_thread_heap_live_bytes) {
    const live = blocks.filter((block) => !block.free && !block.cached).reduce((sum, block) => sum + block.size, 0);
    assert.equal(api.exports.tsuzuri_thread_heap_live_bytes(), BigInt(live), "the live bytes of the threads heap");
  }
  return { start, end, blocks, small, large, fast };
}

// The capacity of a headered block (> 64 B) that serves `size` bytes: the 16-byte header plus the
// request, rounded up to 16, and never below 32. Requests of 0 to 64 bytes use 4 KiB headerless slabs
// of slot size 16, 32, 48, or 64 bytes (PM20).
export const capacity = (size) => Math.max(32, (size + 31) & ~15);
export const slabClassSize = (size) => (size <= 0 ? 16 : ((size - 1) & ~15) + 16);

function xorshift32(seed) {
  let state = seed | 0;
  return () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return state >>> 0;
  };
}

const holds = (bytes, address, size, value) => {
  for (let index = address, end = address + size; index < end; index++) if (bytes[index] !== value) return false;
  return true;
};

// Hand-derived address cases on headered blocks (> 64 B). Each case starts from a fresh instance, so every address is relative.
export function reuseCases({ fresh }) {
  // A freed block of capacity 96 serves the next request of capacity 96.
  { const api = fresh(); const a = api.allocate(80); api.allocate(600); api.release(a); api.check(); assert.equal(api.allocate(80), a); api.check(); }
  // A freed block of capacity 208 splits into 96 + 112: the first half, then the second half.
  { const api = fresh(); const a = api.allocate(180); api.allocate(600); api.release(a); assert.equal(api.allocate(80), a); api.check(); assert.equal(api.allocate(80), a + 96); api.check(); }
  // Three adjacent blocks of capacity 96 become one block of 288 in any release order; a request of 272 needs 288.
  for (const order of [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]]) {
    const api = fresh();
    const blocks = [api.allocate(80), api.allocate(80), api.allocate(80)];
    api.allocate(80);
    for (const index of order) { api.release(blocks[index]); api.check(); }
    assert.equal(api.allocate(272), blocks[0], `release order ${order}`);
    api.check();
  }
  // A block at the top of the heap that is released and requested again comes back at its address without growth.
  { const api = fresh(); const a = api.allocate(1000); const before = api.memory.buffer.byteLength; api.release(a); api.check(); assert.equal(api.allocate(1000), a); assert.equal(api.memory.buffer.byteLength, before); }
  // Large free blocks are used in address order, whatever the release order.
  for (const order of [["l2", "l1"], ["l1", "l2"]]) {
    const api = fresh();
    const blocks = { l1: api.allocate(1000) };
    api.allocate(80);
    blocks.l2 = api.allocate(1000);
    api.allocate(80);
    for (const name of order) { api.release(blocks[name]); api.check(); }
    assert.equal(api.allocate(1000), blocks.l1, `release order ${order}`);
    api.check();
  }
  // Eight blocks of capacity 96 and a guard: the even ones, then the odd ones, are released; they are only cached
  // until the flush, which merges them back into an empty heap in whatever order it takes them.
  {
    const api = fresh();
    const blocks = Array.from({ length: 8 }, () => api.allocate(80));
    const guard = api.allocate(80);
    blocks.forEach((address, index) => assert.equal(address, blocks[0] + 96 * index));
    assert.equal(guard, blocks[0] + 96 * 8);
    const before = api.memory.buffer.byteLength;
    for (const index of [0, 2, 4, 6, 1, 3, 5, 7]) api.release(blocks[index]);
    api.release(guard);
    assert.equal(api.check().blocks.filter((block) => block.free).length, 0, "nothing is merged before the flush");
    api.flush();
    // The merged block touched the end: the heap is empty again, and grows from its start.
    assert.deepEqual(api.check().blocks, []);
    assert.equal(api.allocate(80), blocks[0]);
    assert.equal(api.allocate(80), blocks[1]);
    assert.equal(api.memory.buffer.byteLength, before);
    api.check();
  }
}

// Sizes around every slab and headered-block step: neighbouring slots/blocks are one slot/capacity apart.
export function boundaryCases({ fresh }) {
  for (const size of [0, 1, 15, 16, 17, 31, 32, 33, 47, 48, 49, 64]) {
    const api = fresh();
    const slotSize = slabClassSize(size);
    const first = api.allocate(size), second = api.allocate(size);
    assert.equal(first % 16, 0, `slab alignment of ${size}`);
    assert.equal(first & 4095, 64, `first slab slot offset of ${size}`);
    assert.equal(second - first, slotSize, `headerless slot spacing of ${size}`);
    api.bytes().fill(0xa5, first, first + size);
    api.release(first);
    assert.equal(api.allocate(size), first, `slab reuse of ${size}`);
    api.release(second);
  }
  for (const size of [65, 80, 511, 512, 513, 528, 1000, 4096, 70000]) {
    const api = fresh();
    const first = api.allocate(size), second = api.allocate(80);
    assert.equal(first % 16, 0, `alignment of ${size}`);
    assert.equal(first, api.firstPayload);
    assert.equal(second - first, capacity(size), `capacity of ${size}`);
    api.bytes().fill(0xa5, first, first + size);
    api.release(first);
    assert.equal(api.allocate(size), first, `reuse of ${size}`);
  }
  // Growing or shrinking across slab classes and headered capacity steps: in place when the current slot/block suffices.
  for (const [from, to] of [[16, 16], [16, 17], [17, 16], [32, 33], [40, 8], [64, 65], [65, 64], [80, 96], [96, 80], [512, 513], [513, 512], [1, 2000], [2000, 1], [64, 70000], [0, 8], [0, 100]]) {
    const api = fresh();
    const block = api.allocate(from);
    api.allocate(80);
    const kept = Math.min(from, to);
    api.bytes().fill(0x3c, block, block + from);
    const moved = api.resize(block, from, to);
    assert.notEqual(moved, 0);
    assert.equal(moved % 16, 0);
    const inPlace = from <= 64 ? to <= slabClassSize(from) : capacity(to) <= capacity(from);
    assert.equal(moved === block, inPlace, `resize ${from} -> ${to}`);
    assert.ok(holds(api.bytes(), moved, kept, 0x3c), `resize ${from} -> ${to} keeps ${kept} bytes`);
  }
  // The copy of a move reads the old size (bounded by slab class size), not the new one: the old block is at the end
  // of the memory here, and 2 MiB above it is beyond the memory.
  {
    const api = fresh();
    const big = api.allocate(2 * 1024 * 1024);
    const old = api.allocate(80);
    api.allocate(80);
    api.bytes().fill(0x4d, old, old + 80);
    api.release(big);
    const moved = api.resize(old, 80, 2 * 1024 * 1024 - 64);
    assert.equal(moved, big);
    assert.ok(holds(api.bytes(), moved, 80, 0x4d));
    api.check();
  }
  // null and zero.
  {
    const api = fresh();
    assert.equal(api.resize(0, 0, 0), 0);
    const block = api.allocate(40);
    assert.equal(api.resize(block, 40, 0), 0);
    assert.equal(api.allocate(40), block);
    const made = api.resize(0, 0, 40);
    assert.notEqual(made, 0);
    assert.equal(made % 16, 0);
  }
}

// A block that touches the end of the heap is given back by lowering the end (the memory itself
// stays); a block in the middle is only linked. The end is read from the heap's own global. A block of
// capacity 528 or less is only cached by its release, and the flush gives it back for real.
export function trimCases({ fresh }) {
  { // one block (capacity 1024)
    const api = fresh();
    const a = api.allocate(1000);
    api.release(a);
    assert.equal(api.probe("probe_end"), api.firstPayload - 16);
    assert.deepEqual(api.check().blocks, []);
  }
  { // two blocks of capacity 624: the lower one first, then the top one, which takes it along
    const api = fresh();
    const start = api.firstPayload - 16;
    const a = api.allocate(600), b = api.allocate(600);
    assert.equal(b, a + 624);
    api.release(a);
    assert.equal(api.probe("probe_end"), start + 1248);
    assert.deepEqual(api.check().blocks, [{ address: start, size: 624, free: true }, { address: start + 624, size: 624, free: false }]);
    api.release(b);
    assert.equal(api.probe("probe_end"), start);
    assert.deepEqual(api.check().blocks, []);
  }
  { // a block in the middle does not lower the end; the top one then takes it along but not the block below
    const api = fresh();
    const start = api.firstPayload - 16;
    const a = api.allocate(600), b = api.allocate(600), c = api.allocate(600);
    const before = api.memory.buffer.byteLength;
    api.release(b);
    assert.equal(api.probe("probe_end"), start + 1872);
    api.release(c);
    assert.equal(api.probe("probe_end"), start + 624);
    assert.deepEqual(api.check().blocks, [{ address: start, size: 624, free: false }]);
    assert.equal(api.allocate(600), b);
    assert.equal(api.memory.buffer.byteLength, before);
    api.release(a);
    api.check();
  }
  { // two blocks of capacity 128: cached by the release, given back by the flush, the lower one first
    const api = fresh();
    const start = api.firstPayload - 16;
    const a = api.allocate(100), b = api.allocate(100);
    assert.equal(b, a + 128);
    api.release(a);
    assert.equal(api.probe("probe_end"), start + 256);
    assert.deepEqual(api.check().blocks, [{ address: start, size: 128, free: false, cached: true }, { address: start + 128, size: 128, free: false }]);
    api.flush();
    assert.deepEqual(api.check().blocks, [{ address: start, size: 128, free: true }, { address: start + 128, size: 128, free: false }]);
    api.release(b);
    api.flush();
    assert.equal(api.probe("probe_end"), start);
    assert.deepEqual(api.check().blocks, []);
  }
  { // requests of 0 and 1 share one 16-byte headerless slab slot class and releasing all slots returns the slab and leaf immediately
    const api = fresh();
    const start = api.firstPayload - 16;
    const zero = api.allocate(0), one = api.allocate(1);
    assert.equal(one - zero, 16);
    api.release(zero);
    assert.equal(api.allocate(0), zero);
    api.release(one);
    api.release(zero);
    assert.equal(api.probe("probe_end"), start);
    assert.deepEqual(api.check().blocks, []);
  }
}

// Growing a headered block (> 64 B) into the free block after it: with a rest of at least 32 the rest stays free, with
// less the block takes it all; PREV_FREE of the block and of the block after are kept right; and a
// request that the neighbour cannot serve moves the block.
// Capacities: 80 bytes -> 96, 128 -> 144, 176 -> 192.
export function absorbCases({ fresh }) {
  { // 96 + 192 = 288; a request of 160 needs 176: the rest of 112 is a free block, which serves a request of 96 (capacity 112) whole
    const api = fresh();
    const a = api.allocate(80), b = api.allocate(176), guard = api.allocate(80);
    api.bytes().fill(0x5a, a, a + 80);
    api.release(b);
    assert.equal(api.resize(a, 80, 160), a);
    assert.ok(holds(api.bytes(), a, 80, 0x5a));
    const start = api.firstPayload - 16;
    assert.deepEqual(api.check().blocks, [{ address: start, size: 176, free: false }, { address: start + 176, size: 112, free: true }, { address: start + 288, size: 96, free: false }]);
    assert.equal(api.allocate(96), a + 176);
    assert.equal(guard, a + 96 + 192);
    api.check();
  }
  { // 96 + 128 = 224 after the release: a request of 176 needs 192 and leaves 32, which is a free block; a request of 192 needs 208 and
    // leaves 16, which stays with the block
    for (const [size, rest] of [[176, 32], [192, 16]]) {
      const api = fresh();
      const a = api.allocate(80), b = api.allocate(112);
      api.allocate(80);
      api.release(b);
      assert.equal(api.resize(a, 80, size), a);
      const start = api.firstPayload - 16;
      const kept = rest === 32 ? 192 : 224;
      const tail = rest === 32 ? [{ address: start + 192, size: 32, free: true }] : [];
      assert.deepEqual(api.check().blocks, [{ address: start, size: kept, free: false }, ...tail, { address: start + 224, size: 96, free: false }]);
    }
  }
  { // 96 + 96 = 192 = a request of 176: nothing is left, and the block after the pair no longer follows a free block
    const api = fresh();
    const a = api.allocate(80), b = api.allocate(80);
    api.allocate(80);
    api.release(b);
    assert.equal(api.resize(a, 80, 176), a);
    api.check();
  }
  { // the block keeps PREV_FREE when the block before it is free (the cached one becomes free in the same flush); releasing it
    // then merges downwards
    const api = fresh();
    const p = api.allocate(80), a = api.allocate(80), b = api.allocate(80);
    api.allocate(80);
    api.release(p);
    api.release(b);
    assert.equal(api.resize(a, 80, 176), a);
    api.check();
    api.release(a);
    api.flush();
    api.check();
    assert.equal(api.allocate(272), p);
    api.check();
  }
  { // 96 + 96 = 192 is less than the 224 that a request of 200 needs: the block moves to the end and its old place is merged
    const api = fresh();
    const a = api.allocate(80), b = api.allocate(80), guard = api.allocate(80);
    api.bytes().fill(0x6b, a, a + 80);
    api.release(b);
    const moved = api.resize(a, 80, 200);
    assert.equal(moved, guard + 96);
    assert.ok(holds(api.bytes(), moved, 80, 0x6b));
    api.flush();
    const start = api.firstPayload - 16;
    assert.deepEqual(api.check().blocks, [{ address: start, size: 192, free: true }, { address: start + 192, size: 96, free: false }, { address: start + 288, size: 224, free: false }]);
  }
  { // the neighbour is free but too small, and the block after it is cached: the flush merges the two and the block grows
    const api = fresh();
    const a = api.allocate(80), b = api.allocate(80), c = api.allocate(112);
    api.allocate(80);
    api.bytes().fill(0x6d, a, a + 80);
    api.release(b);
    api.flush();
    api.release(c);
    assert.equal(api.resize(a, 80, 280), a);
    assert.ok(holds(api.bytes(), a, 80, 0x6d));
    const start = api.firstPayload - 16;
    assert.deepEqual(api.check().blocks, [{ address: start, size: 320, free: false }, { address: start + 320, size: 96, free: false }]);
  }
  { // the neighbour is in use and a block elsewhere is cached: the block moves, and the cached block was released for real on the way
    const api = fresh();
    const a = api.allocate(80);
    api.allocate(80);
    api.allocate(80);
    const spare = api.allocate(80);
    api.allocate(80);
    api.bytes().fill(0x6c, a, a + 80);
    api.release(spare);
    assert.deepEqual(api.check().fast[4], [spare - 16]);
    const moved = api.resize(a, 80, 176);
    assert.notEqual(moved, a);
    assert.ok(holds(api.bytes(), moved, 80, 0x6c));
    const lists = api.check();
    assert.deepEqual([lists.small[4], lists.fast[4]], [[spare - 16], [a - 16]]);
  }
  { // the memory above the end holds the stale header of a free block (b and c were merged and given back to the end):
    // a block that ends at the end must not read it as a neighbour; it grows in place instead
    const api = fresh();
    const p = api.allocate(80);
    api.allocate(80);
    const a = api.allocate(80), b = api.allocate(600), c = api.allocate(600);
    api.bytes().fill(0x7d, a, a + 80);
    api.release(p);
    api.release(b);
    api.release(c);
    api.check();
    assert.equal(api.probe("probe_end"), a + 80);
    // 96 + the stale 624 would serve a request of 200 (capacity 224) if the stale header were read
    const moved = api.resize(a, 80, 200);
    assert.equal(moved, a);
    assert.ok(holds(api.bytes(), moved, 80, 0x7d));
    assert.equal(api.probe("probe_end"), a - 16 + 224);
    api.check();
  }
}

// Free blocks of capacity 32 to 528 wait in a list per capacity, last in first out, and a request takes
// from the smallest list that serves it; larger free blocks are in one list in address order and a
// request takes the first that fits.
export function binCases({ fresh }) {
  { // last in, first out
    const api = fresh();
    const a0 = api.allocate(80);
    api.allocate(80);
    const a2 = api.allocate(80);
    api.allocate(80);
    api.allocate(80);
    api.release(a0);
    api.release(a2);
    api.flush();
    assert.deepEqual(api.check().small[4], [a0 - 16, a2 - 16]);
    assert.equal(api.allocate(80), a0);
    assert.equal(api.allocate(80), a2);
    assert.deepEqual(api.check().small[4], []);
  }
  { // the smallest list that serves the request: a request of capacity 112 takes the block of 128 (the 16 left stay with it)
    const api = fresh();
    const x = api.allocate(80);
    api.allocate(80);
    const y = api.allocate(112);
    api.allocate(80);
    const z = api.allocate(176);
    api.allocate(80);
    for (const block of [x, y, z]) api.release(block);
    api.flush();
    const lists = api.check().small;
    assert.deepEqual([lists[4], lists[6], lists[10]], [[x - 16], [y - 16], [z - 16]]);
    assert.equal(api.allocate(88), y);
    assert.equal(api.allocate(160), z);
    assert.equal(api.allocate(80), x);
    assert.deepEqual(api.check().small.flat(), []);
  }
  { // a block of 192 serves a request of 96 and keeps 96 in the list of 96, which then serves a request of 80 whole
    const api = fresh();
    const z = api.allocate(176);
    api.allocate(80);
    api.release(z);
    api.flush();
    assert.equal(api.allocate(80), z);
    assert.deepEqual(api.check().small[4], [z - 16 + 96]);
    assert.equal(api.allocate(80), z + 96);
    assert.deepEqual(api.check().small.flat(), []);
  }
  { // the rest of a block is split off from 32 bytes up: 128 -> 96 + 32 (the smallest list)
    const api = fresh();
    const y = api.allocate(112);
    api.allocate(80);
    api.release(y);
    api.flush();
    assert.deepEqual(api.check().small[6], [y - 16]);
    assert.equal(api.allocate(80), y);
    const lists = api.check().small;
    assert.deepEqual([lists[0], lists[6]], [[y - 16 + 96], []]);
  }
  { // no small list serves the request: the first large block is split and its rest stays in the large list
    const api = fresh();
    const l1 = api.allocate(1000);
    api.allocate(80);
    api.release(l1);
    assert.deepEqual(api.check().large, [l1 - 16]);
    assert.equal(api.allocate(80), l1);
    assert.deepEqual(api.check().large, [l1 - 16 + 96]);
  }
  { // first fit by address among large blocks (capacities 1024 and 2016): 1520 does not fit the first; the rest of 496 is a small list
    const api = fresh();
    const l1 = api.allocate(1000);
    api.allocate(80);
    const l2 = api.allocate(2000);
    api.allocate(80);
    api.release(l2);
    api.release(l1);
    assert.deepEqual(api.check().large, [l1 - 16, l2 - 16]);
    assert.equal(api.allocate(1500), l2);
    const lists = api.check();
    assert.deepEqual(lists.large, [l1 - 16]);
    assert.deepEqual(lists.small[29], [l2 - 16 + 1520]);
  }
  { // 528 is the largest capacity with a list of its own, 544 the smallest large one
    const api = fresh();
    const small = api.allocate(512);
    api.allocate(80);
    const large = api.allocate(513);
    api.allocate(80);
    api.release(small);
    api.release(large);
    const cached = api.check();
    assert.deepEqual(cached.fast[31], [small - 16]);
    assert.deepEqual(cached.large, [large - 16]);
    api.flush();
    const lists = api.check();
    assert.deepEqual(lists.small[31], [small - 16]);
    assert.deepEqual(lists.large, [large - 16]);
    assert.equal(api.allocate(512), small);
    assert.deepEqual(api.check().small[31], []);
    assert.equal(api.allocate(513), large);
    assert.deepEqual(api.check().large, []);
  }
  { // the rest of a large block takes its place in the large list while it is above 528, and goes to a list of its own from 528 down
    for (const [size, list] of [[460, "large"], [470, "small"]]) {
      const api = fresh();
      const l = api.allocate(1000);
      api.allocate(80);
      api.release(l);
      assert.equal(api.allocate(size), l);
      const lists = api.check();
      const rest = l - 16 + capacity(size);
      if (list === "large") assert.deepEqual([lists.large, lists.small[31]], [[rest], []]);
      else assert.deepEqual([lists.large, lists.small[31]], [[], [rest]]);
    }
  }
}

// A headered block (> 64 B) of capacity up to 528 that is released is cached on the list of its capacity, last in first out:
// it stays a block in use for every other block, so nothing merges and the end of the heap does not move
// until the flush. A request of exactly that capacity pops it; any other request that would have to grow the
// heap releases the cached blocks for real first.
export function fastCases({ fresh }) {
  { // pop in the reverse order of the release; a pop leaves the bit of its list set until the flush
    const api = fresh();
    const a0 = api.allocate(80);
    api.allocate(80);
    const a2 = api.allocate(80);
    api.allocate(80);
    api.allocate(80);
    api.release(a0);
    api.release(a2);
    const cached = api.check();
    assert.deepEqual(cached.fast[4], [a2 - 16, a0 - 16]);
    assert.deepEqual(cached.blocks.filter((block) => block.cached).map((block) => block.address), [a0 - 16, a2 - 16]);
    assert.equal(api.allocate(80), a2);
    assert.equal(api.allocate(80), a0);
    assert.deepEqual(api.check().fast[4], []);
    assert.equal(api.probe("probe_fastmask"), 16, "the bit of the emptied list stays");
    api.flush();
    assert.equal(api.probe("probe_fastmask"), 0);
    api.check();
  }
  { // nothing merges before the flush; the flush merges all three neighbours (96 + 96 + 96 = 288) in the order it takes them
    const api = fresh();
    const a = api.allocate(80), b = api.allocate(80), c = api.allocate(80);
    const guard = api.allocate(80);
    const start = api.firstPayload - 16;
    api.release(b);
    api.release(a);
    api.release(c);
    const cached = api.check();
    assert.equal(cached.blocks.filter((block) => block.free).length, 0);
    assert.deepEqual(cached.fast[4], [c - 16, a - 16, b - 16]);
    api.flush();
    const flushed = api.check();
    assert.deepEqual(flushed.blocks, [{ address: start, size: 288, free: true }, { address: start + 288, size: 96, free: false }]);
    assert.deepEqual([flushed.small[16], flushed.small.flat().length], [[a - 16], 1]);
    assert.equal(guard, a + 288);
  }
  { // only the exact capacity is popped: a request of 80 (capacity 96) is served by the block of 112 after the flush, whole
    const api = fresh();
    const x = api.allocate(96);
    api.allocate(80);
    api.release(x);
    assert.deepEqual(api.check().fast[5], [x - 16]);
    assert.equal(api.allocate(80), x);
    const after = api.check();
    assert.deepEqual(after.fast.flat(), []);
    assert.equal(api.probe("probe_fastmask"), 0, "the flush cleared the bits");
    assert.equal(after.blocks[0].size, 112);
  }
  { // a request that would grow the heap flushes first: 100 blocks of capacity 96 become one block of 9600
    const api = fresh();
    const blocks = Array.from({ length: 100 }, () => api.allocate(80));
    api.allocate(80);
    for (const block of blocks) api.release(block);
    const end = api.probe("probe_end"), size = api.memory.buffer.byteLength;
    assert.equal(api.allocate(8000), blocks[0]);
    assert.equal(api.probe("probe_end"), end);
    assert.equal(api.memory.buffer.byteLength, size);
    const lists = api.check();
    assert.deepEqual(lists.large, [blocks[0] - 16 + 8016]);
    assert.deepEqual(lists.fast.flat(), []);
  }
  { // a cached block that touches the end keeps the end where it is until the flush
    const api = fresh();
    const start = api.firstPayload - 16;
    const a = api.allocate(80);
    api.release(a);
    assert.equal(api.probe("probe_end"), start + 96);
    assert.deepEqual(api.check().blocks, [{ address: start, size: 96, free: false, cached: true }]);
    api.flush();
    assert.equal(api.probe("probe_end"), start);
    assert.deepEqual(api.check().blocks, []);
  }
  { // 528 is the largest capacity that is cached and popped: the block released last is the one that comes back
    const api = fresh();
    const x = api.allocate(512);
    api.allocate(80);
    const y = api.allocate(512);
    api.allocate(80);
    api.release(x);
    api.release(y);
    assert.equal(api.allocate(512), y);
    assert.deepEqual(api.check().fast[31], [x - 16]);
  }
  { // a request of any other capacity does not touch the cache while a list can serve it
    const api = fresh();
    const x = api.allocate(80);
    api.allocate(80);
    const y = api.allocate(112);
    api.allocate(80);
    const z = api.allocate(200);
    api.allocate(80);
    api.release(y);
    api.release(z);
    api.flush();
    api.release(x);
    assert.equal(api.allocate(140), z);
    assert.deepEqual(api.check().fast[4], [x - 16], "the cached block of 96 is still there");
  }
}

// A headered block at the end of the heap grows in place: the end moves up by what it needs, the bytes stay where they are, and the
// flag of a free block before it is kept.
export function topGrowthCases({ fresh }) {
  { // a Vec that doubles from 80 bytes past 1 MiB never moves and leaves an empty heap behind
    const api = fresh();
    const start = api.firstPayload - 16;
    let block = api.resize(0, 0, 80);
    assert.equal(block, api.firstPayload);
    let size = 80;
    for (let next = 160; next <= 80 * 2 ** 14; next *= 2) {
      api.bytes().fill(next & 0xff, block, block + size);
      const moved = api.resize(block, size, next);
      assert.equal(moved, block, `grown to ${next}`);
      assert.ok(holds(api.bytes(), block, size, next & 0xff), `grown to ${next}: the bytes stay`);
      size = next;
      assert.equal(api.probe("probe_end"), start + capacity(next));
      api.check();
    }
    api.release(block);
    assert.equal(api.probe("probe_end"), start);
    assert.deepEqual(api.check().blocks, []);
  }
  { // the free block before it stays free, and PREV_FREE stays set
    const api = fresh();
    const start = api.firstPayload - 16;
    const p = api.allocate(600), a = api.allocate(80);
    api.release(p);
    api.bytes().fill(0x42, a, a + 80);
    assert.equal(api.resize(a, 80, 200), a);
    assert.ok(holds(api.bytes(), a, 80, 0x42));
    assert.deepEqual(api.check().blocks, [{ address: start, size: 624, free: true }, { address: start + 624, size: 224, free: false }]);
  }
  { // growth across pages grows the memory by whole pages, exactly
    const api = fresh();
    const start = api.firstPayload - 16;
    const block = api.allocate(80);
    const bytes = 4 * 1024 * 1024;
    assert.equal(api.resize(block, 80, bytes), block);
    const end = start + capacity(bytes);
    assert.equal(api.probe("probe_end"), end);
    assert.equal(api.memory.buffer.byteLength, Math.ceil(end / 65536) * 65536);
  }
  { // a block that has a neighbour above it does not grow in place
    const api = fresh();
    const a = api.allocate(80);
    api.allocate(80);
    assert.notEqual(api.resize(a, 80, 200), a);
    api.check();
  }
}

// A request that would cut a rest of 64 KiB or more, and at least four times its own size, from a free block of the large list
// leaves the block alone while the end of the heap can grow, so that the hole stays whole for the next large request (a
// freed 6 MB block that medium requests had cut up made the next 6 MB request grow the heap past 16 MiB in the matrix suite).
// The search goes on past such a block: the first matching block is always passed over, and skipping a second or further
// block is allowed only while `@tz.heap.skipped` (bytes served from the end while a large free block exists, capped above
// 16 KiB and reset to 0 when a request of 64 KiB or more reuses a free block) plus the current request is at most 16 KiB;
// otherwise the first block that was passed over is cut at once. When the end cannot grow, the first block that was passed
// over is cut as well. Only blocks of at most twice the largest recent request are passed over (see the last cases).
// Capacities: capacity(100000) = 100016, capacity(10000) = 10016, capacity(40000) = 40016, capacity(30000) = 30016.
export function holeCases({ fresh }) {
  // A hole of `size` bytes below a guard block, and the address that a request of `request` bytes gets.
  const served = (size, request) => {
    const api = fresh();
    const hole = api.allocate(size), guard = api.allocate(80);
    api.release(hole);
    const block = api.allocate(request);
    api.check();
    return { api, hole, guard, block };
  };
  { // the end serves it: the guard's block has capacity 96, so the new block follows it, and the hole is whole
    const { api, hole, guard, block } = served(1000000, 2000);
    assert.equal(block, guard + 96);
    assert.equal(api.allocate(1000000), hole);
    api.check();
  }
  // rest = 100016 - 10016 = 90000: 64 KiB or more and four times 10016 is 40064: the end
  { const { hole, guard, block } = served(100000, 10000); assert.equal(block, guard + 96); assert.notEqual(block, hole); }
  // rest = 60000 is under 64 KiB, and rest = 70000 is under four times 30016: the hole is cut
  assert.equal(served(100000, 40000).block, served(100000, 40000).hole);
  assert.equal(served(100000, 30000).block, served(100000, 30000).hole);
  // the thresholds: capacity(75536) = 75552 and a request of capacity 10016 leave exactly 65536 (the end); capacity(75520) = 75536
  // leaves 65520 (the hole)
  { const { guard, block } = served(75536, 10000); assert.equal(block, guard + 96); }
  { const { hole, block } = served(75520, 10000); assert.equal(block, hole); }
  // four times the request: capacity(20000) = 20016 and 4 * 20016 = 80064; capacity(100064) = 100080 leaves exactly that (the end),
  // capacity(100048) = 100064 leaves 80048, a little less (the hole)
  { const { guard, block } = served(100064, 20000); assert.equal(block, guard + 96); }
  { const { hole, block } = served(100048, 20000); assert.equal(block, hole); }
  { // the end cannot grow: the hole is cut after all
    const api = fresh();
    const hole = api.allocate(1000000);
    api.allocate(80);
    api.release(hole);
    const end = api.probe("probe_end");
    api.allocate(LIMIT - end - 16);
    assert.equal(api.memory.buffer.byteLength, LIMIT);
    assert.equal(api.allocate(2000), hole);
    assert.equal(api.memory.buffer.byteLength, LIMIT);
    api.check();
  }
  { // the matrix suite's pattern: a 6 MB block is freed, medium blocks follow, and the 6 MB request returns to the hole
    const api = fresh();
    api.allocate(6000000);
    const copy = api.allocate(6000000);
    api.allocate(80);
    api.release(copy);
    const medium = [api.allocate(36000), api.allocate(36000), api.allocate(12000)];
    assert.equal(api.allocate(6000000), copy);
    assert.ok(api.memory.buffer.byteLength <= LIMIT);
    for (const block of medium) api.release(block);
    api.check();
  }
  // Several holes at once, each below a block that stays in use so that they never merge: holes[i] is the payload of the free
  // block that held `sizes[i]` bytes, and pins[i] the block above it (capacity 96).
  const pinned = (sizes) => {
    const api = fresh();
    const holes = [], pins = [];
    for (const size of sizes) { holes.push(api.allocate(size)); pins.push(api.allocate(80)); }
    for (const hole of holes) api.release(hole);
    assert.deepEqual(api.check().large, holes.map((hole) => hole - 16), "the holes are in the large list in address order");
    return { api, holes, pins, end: api.probe("probe_end"), bytes: api.memory.buffer.byteLength };
  };
  { // the first hole would be cut wastefully (rest 980000), a later one fits exactly: it serves the request and the end stays
    const { api, holes, end, bytes } = pinned([1000000, 20000]);
    assert.equal(api.allocate(20000), holes[1]);
    assert.equal(api.probe("probe_end"), end);
    assert.equal(api.memory.buffer.byteLength, bytes);
    assert.deepEqual(api.check().large, [holes[0] - 16]);
  }
  { // the same with a hole in between that is too small, and with a later hole that is not the best fit: the first block that
    // is not cut wastefully wins (capacity(25008) = 25024 leaves a rest of 5008, which stays free), not the exact one after it
    const { api, holes, end } = pinned([1000000, 5000, 25008, 20000]);
    assert.equal(api.allocate(20000), holes[2]);
    assert.equal(api.probe("probe_end"), end);
    assert.deepEqual(api.check().large, [holes[0] - 16, holes[1] - 16, holes[2] - 16 + capacity(20000), holes[3] - 16]);
  }
  { // every hole that fits would be cut wastefully: the end serves it and every hole stays
    const { api, holes, pins, end } = pinned([1000000, 900000, 800000]);
    assert.equal(api.allocate(10000), pins[2] + 96);
    assert.equal(api.probe("probe_end"), end + capacity(10000));
    assert.deepEqual(api.check().large, holes.map((hole) => hole - 16));
  }
  { // a small headered request that no list serves is kept off the hole as well: a block cut from a hole of exactly the size of a later
    // request would make that request grow the heap
    const { api, holes, pins, end } = pinned([1000000]);
    assert.equal(api.allocate(80), pins[0] + 96);
    assert.equal(api.probe("probe_end"), end + 96);
    assert.deepEqual(api.check().large, [holes[0] - 16]);
  }
  { // the end cannot grow: the first hole that was passed over is cut, although later blocks are passed over as well and a block
    // that is too small comes last
    const { api, holes } = pinned([1000000, 900000, 800000, 5008]);
    api.allocate(LIMIT - api.probe("probe_end") - 16);
    assert.equal(api.memory.buffer.byteLength, LIMIT);
    assert.equal(api.allocate(10000), holes[0]);
    assert.deepEqual(api.check().large, [holes[0] - 16 + capacity(10000), holes[1] - 16, holes[2] - 16, holes[3] - 16]);
  }
  { // the end cannot grow, but a later hole is not cut wastefully: it serves the request, and the first hole stays whole
    const { api, holes } = pinned([1000000, 20000]);
    api.allocate(LIMIT - api.probe("probe_end") - 16);
    assert.equal(api.allocate(20000), holes[1]);
    assert.deepEqual(api.check().large, [holes[0] - 16]);
  }
  { // GC23 review: a large request (>= 64 KiB) taking `another -> reuseheld` resets the
    // skipped-byte budget so later small requests do not cut the remaining preserved holes.
    const api = fresh();
    const h0 = api.allocate(1048576);
    api.allocate(80);
    const h1 = api.allocate(1048576);
    api.allocate(80);
    api.release(h0);
    api.allocate(20000); // single hole held -> served from top, pushes skipped past 16 KiB
    api.release(h1);
    const large = api.allocate(131056); // capacity 128 KiB -> another -> reuseheld on h0
    assert.equal(large, h0);
    const endBefore = api.probe("probe_end");
    const small = api.allocate(10000);
    assert.equal(small, endBefore + 16, "skipped budget must have been reset by reuseheld");
    assert.deepEqual(api.check().large, [h0 - 16 + capacity(131056), h1 - 16]);
  }
  // The bound on holes that are kept: a block of more than twice the largest recent request is cut like any other, because no
  // recent request has come near it (a heap of blocks of up to a few hundred KB would otherwise grow to its limit around the big
  // free blocks that merging leaves). @tz.heap.largest is the largest capacity asked of the lists of large blocks; every such
  // request first takes 1/64 off it (x - x / 64, rounded down), then raises it to its own capacity if that is larger.
  { // the arithmetic: capacity 100016, then requests of capacity 96 (which reach the large list when no small list serves them)
    const api = fresh();
    assert.equal(api.probe("probe_largest"), 0);
    api.allocate(100000);
    assert.equal(api.probe("probe_largest"), 100016);
    api.allocate(100000);
    assert.equal(api.probe("probe_largest"), 100016, "a request as large as it keeps it");
    api.allocate(80);
    assert.equal(api.probe("probe_largest"), 100016 - 1562, "100016 / 64 = 1562 (rounded down)");
    api.allocate(80);
    assert.equal(api.probe("probe_largest"), 98454 - 1538, "98454 / 64 = 1538");
    api.allocate(200000);
    assert.equal(api.probe("probe_largest"), 200016, "a larger request raises it");
    // a request that a small list serves does not reach the large list
    const cached = api.allocate(80);
    api.allocate(80);
    api.release(cached);
    api.flush();
    const before = api.probe("probe_largest");
    assert.equal(api.allocate(80), cached);
    assert.equal(api.probe("probe_largest"), before);
  }
  { // 100 blocks of capacity 2016 merge into a hole of 201600, 100 times the largest request: a request of 3000 cuts it
    const api = fresh();
    const blocks = Array.from({ length: 100 }, () => api.allocate(2000));
    api.allocate(80);
    for (const block of blocks) api.release(block);
    assert.deepEqual(api.check().large, [blocks[0] - 16]);
    const end = api.probe("probe_end");
    assert.equal(api.allocate(3000), blocks[0]);
    assert.equal(api.probe("probe_end"), end);
    api.check();
  }
  // Two blocks of capacity 100016 merge into a hole of 200032, which is kept while twice the largest recent request, after the
  // 1/64 that the request itself takes off, is at least that. The last large request is a block of capacity 101616, then
  // 101616 - 1587 = 100029 and half the hole, 100016, is below it: the end serves the request; for capacity 101600 it is
  // 101600 - 1587 = 100013, below half the hole: the hole is cut.
  for (const [size, kept] of [[101600, true], [101584, false]]) {
    const api = fresh();
    const a = api.allocate(100000), b = api.allocate(100000);
    api.allocate(80);
    const last = api.allocate(size);
    assert.equal(b, a + 100016);
    api.release(a);
    api.release(b);
    assert.deepEqual(api.check().large, [a - 16]);
    assert.equal(api.allocate(10000), kept ? last + capacity(size) : a, `the last large request has capacity ${capacity(size)}`);
    assert.deepEqual(api.check().large, kept ? [a - 16] : [a - 16 + capacity(10000)]);
  }
  // The bound itself: a last large request of capacity 102400 leaves 102400 - 1600 = 100800 after the 1/64, and a hole of 100 blocks
  // of capacity 2016 is 201600 = 2 * 100800: it is kept (twice the largest recent request is not more than that). With one
  // more block of capacity 96 merged into it, 201696 is more than twice 100800: it is cut.
  for (const [extra, kept] of [[false, true], [true, false]]) {
    const api = fresh();
    const blocks = Array.from({ length: 100 }, () => api.allocate(2000));
    const small = extra ? api.allocate(80) : 0;
    api.allocate(80);
    const last = api.allocate(102384);
    for (const block of blocks) api.release(block);
    if (extra) { api.release(small); api.flush(); }
    assert.deepEqual(api.check().large, [blocks[0] - 16]);
    assert.equal(api.allocate(3000), kept ? last + 102400 : blocks[0], `a hole of ${extra ? 201696 : 201600}`);
  }
  { // a hole is kept for the requests that follow and let go after about 44 of them: with 1000000 bytes (capacity 1000016) the
    // bound is half of that, and 63/64 per request halves the largest recent request (984391 after the guard) in 44 steps
    const api = fresh();
    const hole = api.allocate(1000000), guard = api.allocate(80);
    api.release(hole);
    const kept = [];
    let request = 0, block = 0;
    while (block !== hole) {
      block = api.allocate(96);
      request++;
      assert.ok(request <= 60, "the hole is let go within 60 requests");
      if (block !== hole) kept.push(block);
    }
    assert.ok(request > 30, `the hole was kept for only ${request - 1} requests`);
    // the requests that left the hole alone were served from the end, one after the other
    kept.forEach((address, index) => assert.equal(address, guard + 96 + 112 * index));
    api.check();
  }
}

// A temporary that is released while a small block allocated after it stays leaves a hole that the small block pins; the
// next temporary of its size, or a size that the hole serves without waste, must find the hole again instead of growing the
// heap. The first version of the rule above looked at the first block that fits only, so every request that was small
// next to the first (largest) hole grew the heap: a program with 3 MB of live data had a full heap after a hundred rounds
// (one more hole of 0.3 MB every second round) and failed after a few thousand. Here the number of holes stays about the
// number of sizes, and the heap stays within twice the largest temporary and the kept blocks.
export function accumulationCases({ fresh }) {
  const rounds = (sizes, count, node) => {
    const api = fresh();
    for (let round = 0; round < count; round++) {
      const temporary = api.allocate(sizes[round % sizes.length]);
      api.allocate(node);
      api.release(temporary);
    }
    const lists = api.check();
    assert.ok(lists.large.length <= sizes.length + 1, `${sizes}: ${lists.large.length} holes`);
    const bound = 2 * Math.max(...sizes) + count * capacity(node) + 2 ** 20;
    assert.ok(api.memory.buffer.byteLength <= bound, `${sizes}: a heap of ${api.memory.buffer.byteLength} bytes`);
  };
  rounds([2400000, 300000], 4000, 48);
  rounds([4500000, 500000], 4000, 48);
  rounds([6000000, 300000], 4000, 100);
  rounds([2400000, 300000, 2000000, 250000, 1500000, 400000, 2200000, 200000], 5000, 48);

  // GC23: repeated rounds of k small parts, one kept block, and one large temporary must stay at <= 2 free blocks
  // and bounded heap size instead of growing every round.
  const grouped = (partCount, partSize, keptSize, largeSize, count) => {
    const api = fresh();
    for (let round = 0; round < count; round++) {
      const parts = Array.from({ length: partCount }, () => api.allocate(partSize));
      api.allocate(keptSize);
      const large = api.allocate(largeSize);
      for (const part of parts) api.release(part);
      api.release(large);
    }
    const lists = api.check();
    assert.ok(lists.large.length <= 2, `grouped(${partCount},${partSize},${keptSize},${largeSize}): ${lists.large.length} holes`);
    const bound = count * capacity(keptSize) + 2 * (partCount * capacity(partSize) + capacity(largeSize));
    assert.ok(api.memory.buffer.byteLength <= bound, `grouped(${partCount},${partSize},${keptSize},${largeSize}): ${api.memory.buffer.byteLength} > ${bound}`);
  };
  grouped(20, 4000, 100, 100000, 300);
  grouped(80, 4096, 128, 1228800, 300);
  grouped(100, 1500, 100, 1000000, 300);

  // GC23: alternating 4 MB temporaries and 100-byte kept blocks (3 per round) must keep all 3 large holes intact
  // (preventing an over-tight rule that caps skipping at 1 block per search).
  {
    const api = fresh();
    const start = api.firstPayload - 16;
    for (let round = 0; round < 300; round++) {
      const layers = [];
      for (let i = 0; i < 3; i++) {
        layers.push(api.allocate(4000000));
        api.allocate(100);
      }
      for (const layer of layers) api.release(layer);
    }
    api.check();
    assert.equal(api.probe("probe_end") - start, 3 * 4000016 + 900 * 128);
  }
}

// Random temporaries of 200 KB to 1.5 MB (one or two per step) between kept blocks of 40 to 240 bytes, of which 1000 are kept
// at a time: at most 4 MB of live data. A heap that serves these from the end whenever the first hole is large, and so
// leaves a hole of another size behind every temporary, runs out of its 16 MiB (21 of 60 seeds within 4000 steps in a
// scratch measurement), where the first-fit heap before it did not on any seed. Every block is stamped at both ends with a
// byte that is never 0 and checked when it is released.
export function boundedLiveCases({ fresh }) {
  const seeds = 12, steps = 3000, kept = 1000;
  for (let seed = 1; seed <= seeds; seed++) {
    const api = fresh();
    const next = xorshift32(seed * 7717);
    const bytes = api.bytes;
    const stamp = (block, id) => {
      block.id = (id % 255) + 1;
      const edge = Math.min(block.size, 64);
      bytes().fill(block.id, block.address, block.address + edge);
      bytes().fill(block.id, block.address + block.size - edge, block.address + block.size);
    };
    const verify = (block) => {
      const edge = Math.min(block.size, 64);
      assert.ok(holds(bytes(), block.address, edge, block.id), `seed ${seed}: the start of block ${block.address} was overwritten`);
      assert.ok(holds(bytes(), block.address + block.size - edge, edge, block.id), `seed ${seed}: the end of block ${block.address} was overwritten`);
    };
    const live = [];
    let serial = 0;
    const make = (size) => {
      const block = { address: api.allocate(size), size, id: 0 };
      assert.equal(block.address % 16, 0);
      stamp(block, ++serial);
      return block;
    };
    for (let step = 0; step < steps; step++) {
      const temporaries = [];
      for (let count = 1 + (next() % 2); count > 0; count--) {
        temporaries.push(make(200000 + (next() % 1300000)));
        live.push(make(40 + (next() % 200)));
        if (live.length > kept) { const old = live.shift(); verify(old); api.release(old.address); }
      }
      for (const block of temporaries) { verify(block); api.release(block.address); }
      if (step % 500 === 0) api.check();
    }
    for (const block of live) { verify(block); api.release(block.address); }
    api.flush();
    assert.deepEqual(api.check().blocks, [], `seed ${seed}: everything released, no block is left`);
    assert.equal(api.allocate(100), api.firstPayload, `seed ${seed}: the heap is whole again`);
  }
}

// The steady churn of benchmarks/heap, replayed: a live set of 3 to 4 MB whose blocks (8 bytes to 16, 32 or 64 KB) are replaced at
// random, so that merging leaves free blocks of 64 KiB and more but no request is ever near them. A heap that keeps every such
// hole for a request that never comes grows to its limit (16 MiB for 3 MB of live data); the first-fit heap before PM05 needs
// about 4.5 MiB. The random numbers are those of benchmarks/heap/reference.mjs.
export function steadyChurnCases({ fresh }) {
  const wrap = (value) => BigInt.asUintN(64, value);
  const step = (state) => wrap((state ^ (state >> 13n)) * 6364136223846793005n + 1442695040888963407n);
  for (const [slots, rounds, spread] of [[100, 10000, 8000], [200, 20000, 4000], [500, 50000, 2000]]) {
    // The second time, a single request of 2.4 MB came first: the bound on the holes lets go of it after a few hundred requests.
    for (const first of [0, 2400000]) {
      const api = fresh();
      const bound = BigInt(spread), count = BigInt(slots);
      if (first) api.release(api.allocate(first));
      let state = 42n;
      const vector = api.allocate(slots * 16);
      const rows = [];
      for (let index = 0; index < slots; index++) {
        state = step(state);
        const size = Number(1n + (state >> 40n) % bound) * 8;
        rows.push({ address: api.allocate(size), size });
      }
      for (let round = 0; round < rounds; round++) {
        state = step(state);
        const slot = Number((state >> 33n) % count);
        const size = Number(1n + (state >> 20n) % bound) * 8;
        const address = api.allocate(size);
        api.release(rows[slot].address);
        rows[slot] = { address, size };
      }
      const bytes = api.memory.buffer.byteLength;
      assert.ok(bytes <= 8 * 2 ** 20, `${slots} slots of up to ${spread * 8} bytes (first request ${first}): a heap of ${bytes} bytes`);
      api.check();
      for (const row of rows) api.release(row.address);
      api.release(vector);
      api.flush();
      assert.deepEqual(api.check().blocks, [], `${slots} slots: everything released, no block is left`);
    }
  }
}

// PM20: 4 KiB headerless slabs for size classes 16, 32, 48, and 64 bytes.
export function slabCases({ fresh }) {
  for (const [classSize, perSlab] of [[16, 252], [32, 126], [48, 84], [64, 63]]) {
    const api = fresh();
    const start = api.firstPayload - 16;
    const slots = Array.from({ length: perSlab + 10 }, (_, i) => {
      const addr = api.allocate(classSize);
      assert.equal(addr % 16, 0, `class ${classSize} slot ${i} 16-byte aligned`);
      api.bytes().fill((i % 251) + 1, addr, addr + classSize);
      return addr;
    });
    const page0 = slots[0] & ~4095;
    const page1 = slots[perSlab] & ~4095;
    assert.equal(slots[0] - page0, 64, `class ${classSize} slab header is 64 bytes`);
    for (let i = 0; i < perSlab; i++) assert.equal(slots[i], page0 + 64 + i * classSize);
    // Consecutive slabs pack with zero inter-slab gap at 4096-byte boundaries.
    assert.equal(page1, page0 + 4096, `class ${classSize} second slab packs contiguously at +4096`);
    api.check();
    // Freeing one slot in a full slab relinks it into partial and serves the next allocation.
    const mid = Math.floor(perSlab / 2);
    api.release(slots[mid]);
    assert.equal(api.allocate(classSize), slots[mid], `class ${classSize} full->partial reuse`);
    api.bytes().fill((mid % 251) + 1, slots[mid], slots[mid] + classSize);
    for (let i = 0; i < slots.length; i++) {
      assert.ok(holds(api.bytes(), slots[i], classSize, (i % 251) + 1), `class ${classSize} slot ${i} intact`);
    }
    // Releasing all slots in shuffled order returns every slab and directory leaf to the heap.
    const next = xorshift32(0x1234 + classSize);
    while (slots.length > 0) {
      const idx = next() % slots.length;
      const [addr] = slots.splice(idx, 1);
      api.release(addr);
    }
    api.flush();
    assert.deepEqual(api.check().blocks, [], `class ${classSize}: empty slabs and L2 leaf released`);
    assert.equal(api.probe("probe_end"), start, `class ${classSize}: heap end lowered back to start`);
    if (api.exports.tsuzuri_thread_heap_live_bytes) {
      assert.equal(api.exports.tsuzuri_thread_heap_live_bytes(), 0n);
    }
  }
}

// The 16 MiB limit: requests above 16777184 fail the size check, and the last page cannot be passed.
export function limitCases({ fresh }) {
  for (const size of [MAX_REQUEST + 1, 2 ** 40]) assert.throws(() => fresh().allocate(size), WebAssembly.RuntimeError, `allocate ${size}`);
  assert.throws(() => fresh().resize(0, 0, MAX_REQUEST + 1), WebAssembly.RuntimeError);
  {
    const api = fresh();
    const block = api.allocate(16);
    assert.throws(() => api.resize(block, 16, MAX_REQUEST + 1), WebAssembly.RuntimeError);
  }
  // The block that ends exactly at the limit fits; one byte more does not.
  {
    const api = fresh();
    const size = LIMIT - (api.firstPayload - 16) - 16;
    assert.equal(api.allocate(size), api.firstPayload);
    assert.equal(api.memory.buffer.byteLength, LIMIT);
    assert.throws(() => api.allocate(1), WebAssembly.RuntimeError);
  }
  assert.throws(() => { const api = fresh(); api.allocate(LIMIT - (api.firstPayload - 16) - 15); }, WebAssembly.RuntimeError);
  // Near-limit fallback: when only 32 bytes remain below LIMIT (< 4 KiB, so a new slab cannot fit),
  // a 16-byte request still succeeds via the headered block fallback and traps on the next request.
  {
    const api = fresh();
    const leave32 = LIMIT - (api.firstPayload - 16) - 16 - 32;
    const bulk = api.allocate(leave32);
    const tail = api.allocate(16);
    assert.equal(tail, bulk + capacity(leave32));
    assert.throws(() => api.allocate(1), WebAssembly.RuntimeError);
    api.release(tail);
    api.release(bulk);
    api.flush();
    assert.deepEqual(api.check().blocks, []);
  }
  // A headered block at the end grows in place up to the limit and no further: the one past it is refused by the grow and by the
  // fallback, which is an allocation that does not fit either.
  {
    const api = fresh();
    const block = api.allocate(80);
    const exact = LIMIT - (api.firstPayload - 16) - 16;
    assert.equal(api.resize(block, 80, exact), block);
    assert.equal(api.memory.buffer.byteLength, LIMIT);
    api.check();
    assert.throws(() => api.resize(block, exact, exact + 1), WebAssembly.RuntimeError);
  }
}

// 20000 random allocations, releases and resizes of up to 512 live blocks. A reference model of
// the live blocks checks alignment, that payloads never overlap or leave the heap, and that every
// block keeps its bytes (each is filled with its own id) through moves, until the last release:
// then the heap is whole again and serves the first request at the address of the very first block.
export function stress({ fresh }, { seed = 0x9e3779b9, operations = 20000, maxLive = 512 } = {}) {
  const api = fresh();
  const bytes = () => api.bytes();
  const next = xorshift32(seed);
  const size = () => ((next() & 7) === 7 ? 601 + (next() % 69400) : next() % 601);
  const live = [];
  let serial = 0, first = null;
  const check = (block, label) => {
    assert.equal(block.address % 16, 0, `${label}: alignment`);
    assert.ok(block.address >= api.firstPayload && block.address + block.size <= api.memory.buffer.byteLength, `${label}: inside the heap`);
    if (block.size === 0) return;
    for (const other of live) {
      if (other === block || other.size === 0) continue;
      assert.ok(block.address + block.size <= other.address || other.address + other.size <= block.address, `${label}: ${block.id} overlaps ${other.id}`);
    }
  };
  const fill = (block) => bytes().fill(block.id & 0xff, block.address, block.address + block.size);
  const verify = (block, count, label) => assert.ok(holds(bytes(), block.address, count, block.id & 0xff), `${label}: block ${block.id} lost its bytes`);
  const release = (index) => {
    const [block] = live.splice(index, 1);
    verify(block, block.size, "release");
    api.release(block.address);
  };
  for (let step = 0; step < operations; step++) {
    if (step % 50 === 0) api.check();
    const operation = next() & 3;
    if (operation < 2 && live.length < maxLive || live.length === 0) {
      const block = { id: ++serial, size: size(), address: 0 };
      block.address = api.allocate(block.size);
      if (first === null) first = block.address;
      live.push(block);
      check(block, "allocate");
      fill(block);
    } else if (operation === 3 && live.length > 0) {
      const block = live[next() % live.length];
      const wanted = size();
      const moved = api.resize(block.address, block.size, wanted);
      if (wanted === 0) {
        assert.equal(moved, 0, "resize to 0 releases");
        live.splice(live.indexOf(block), 1);
        continue;
      }
      const previous = block.address;
      block.address = moved;
      const count = Math.min(block.size, wanted);
      // The old bytes are in place at the new address before anything is rewritten.
      verify(block, count, `resize ${block.size} -> ${wanted} from ${previous}`);
      block.size = wanted;
      check(block, "resize");
      fill(block);
    } else {
      release(next() % live.length);
    }
  }
  while (live.length > 0) release(next() % live.length);
  api.flush();
  const whole = api.check();
  assert.deepEqual(whole.blocks, [], "everything released: no block is left");
  assert.equal(api.allocate(100), api.firstPayload, "everything released: the heap is whole again");
  assert.ok(api.memory.buffer.byteLength <= LIMIT);
  assert.ok(serial > operations / 4, "allocations happened");
}

export function runHeapTests({ targets = ["wasm32"], optimizations = [0, 3], extraCases = [] } = {}) {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-wasm-heap-"));
  try {
    for (const target of targets) {
      for (const optimization of optimizations) {
        const module = buildHeap({ target, optimization, directory });
        const context = { fresh: () => instantiate(module, target), target, optimization };
        slabCases(context);
        reuseCases(context);
        trimCases(context);
        absorbCases(context);
        binCases(context);
        fastCases(context);
        topGrowthCases(context);
        holeCases(context);
        accumulationCases(context);
        boundedLiveCases(context);
        steadyChurnCases(context);
        boundaryCases(context);
        limitCases(context);
        stress(context);
        for (const run of extraCases) run(context);
      }
      console.log(`WASM heap (${target}): reuse, cache, flush, coalescing, top return and growth, holes kept for large requests (only near the recent ones) and found again among many, bounded live data, steady churn, absorption, boundary sizes, resize, limits and a 20000-operation stress passed at O0/O3`);
    }
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const choice = process.argv[2] ?? "both";
  assert.ok(["wasm32", "wasm64", "both"].includes(choice), "usage: node tests/wasm_heap.mjs [wasm32|wasm64|both]");
  const targets = choice === "both" ? ["wasm32", "wasm64"] : [choice];
  if (targets.includes("wasm64") && !memory64Supported()) {
    if (choice === "wasm64") {
      console.error("tests/wasm_heap.mjs wasm64 needs memory64 (Node.js 24 or newer): npx --yes --package=node@24 node tests/wasm_heap.mjs wasm64");
      process.exit(1);
    }
    console.log("WASM heap (wasm64): skipped, memory64 needs Node.js 24 or newer");
    targets.splice(targets.indexOf("wasm64"), 1);
  }
  runHeapTests({ targets });
}
