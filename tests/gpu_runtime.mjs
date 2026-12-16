import assert from "node:assert/strict";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir, totalmem } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { createGpuImports, createWebGpu } from "../src/runtime/webgpu.mjs";
import { fakeProvider } from "./gpu_runtime_provider.mjs";

// F09 Phase 2: `Gpu.request Gpu.WebGpu` in the language runtime. The loader paths (no library, a wrong version, a
// library that lacks functions, a library in the working directory), the failures of the native runtime (a C host,
// tests/gpu_runtime_host.c, drives it against a fake wgpu-native, tests/gpu_runtime_fake.c, that is dangerous in the way
// that the real one is: it hands out invalid objects and aborts when one is submitted), the pointers of the WASM host,
// and the opt-in WASM imports run everywhere; the dispatch checks need a real WebGPU implementation and run with
// TSUZURI_WEBGPU=1. TSUZURI_SANITIZE=1 builds the C side with AddressSanitizer and UBSan.
//   native: wgpu-native 29 (TSUZURI_WEBGPU_LIBRARY names it when it is not on the default search path)
//   WASM:   the `webgpu` binding of TSUZURI_WEBGPU_MODULE under Node.js 24 or newer (JavaScript Promise Integration)
const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const directory = mkdtempSync(join(tmpdir(), "tsuzuri-gpu-runtime-"));
const useGpu = process.env.TSUZURI_WEBGPU === "1";
const windows = process.platform === "win32";
const executable = windows ? ".exe" : "";
const notes = [];

function execute(program, args, { env = {}, success = true, timeout = 300000, cwd } = {}) {
  const merged = { ...process.env, ...env };
  for (const key of Object.keys(merged)) if (merged[key] === undefined) delete merged[key];
  const result = spawnSync(program, args, { encoding: "utf8", timeout, cwd, maxBuffer: 8 * 1024 * 1024, env: merged });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const cli = (args, success) => execute(compiler, args, { success });
const project = (name, source) => {
  const path = join(directory, name);
  mkdirSync(path);
  writeFileSync(join(path, "Main.tz"), source);
  return path;
};
const trapped = result => result.status !== 0;
// With TSUZURI_GPU_DEBUG the runtime traces each dispatch as `map|init <lanes> lanes, kinds 0x<out><in>` (1 is a 32-bit
// integer lane, 2 f32, 3 f16): the count of dispatches per kind shows that the device ran the kernels.
const dispatched = text => {
  const tally = {};
  for (const [, , , kinds] of text.matchAll(/^tsuzuri gpu: webgpu: (map|init) (\d+) lanes, kinds 0x([0-9a-f]{4})$/gm)) tally[kinds] = (tally[kinds] ?? 0) + 1;
  return tally;
};
// The sweeps use 8 nonzero lane counts (a zero count dispatches nothing).
const sweepDispatches = { "0101": 32, "0102": 8, "0201": 16, "0202": 8 };
const halfDispatches = { "0201": 8, "0203": 8, "0301": 16, "0302": 8, "0303": 8 };

// Every call below is a kernel of its own call site: strict i32 and i32u lanes (bit for bit with the CPU reference)
// and relaxed f32 lanes (compared with the reference within 1e-5, or exactly for an integer result).
const common = `def mix :: i32 -> i32
fn mix value = (value * 1664525 + 1013904223) ^ (Bits.ushr value 13)

def scramble :: i32u -> i32u
fn scramble value = value * 1664525i32u + 1013904223i32u

def poly :: f32 -> f32
fn poly value = ((value * 0.5 + 0.25) * value + 0.125) * value + 1.0

def above :: f32 -> i32
fn above value = if value > 1.0 then 1 else 0

def sample :: i32 -> f32
fn sample index = (index as f32) * 0.015625 + 0.5

def near :: f32 -> f32 -> f32 -> bool
fn near tolerance actual expected = Math.abs (actual - expected) <= tolerance * Math.abs expected

def available :: bool
fn available = Result.is_ok (ref (Gpu.request Gpu.WebGpu))

def strict_mismatches :: i32 -> i32
fn strict_mismatches count = {
    let reference = Result.get (Gpu.request Gpu.CpuReference);
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let expected = Gpu.to_array (Gpu.map (ref reference) mix (Gpu.init (ref reference) (count as i64) (\\index -> index * 3 - 7)));
    let actual = Gpu.to_array (Gpu.map (ref device) mix (Gpu.init (ref device) (count as i64) (\\index -> index * 3 - 7)));
    let mut wrong = 0;
    for index in 0i64 ..= ((count as i64) - 1) do
        if actual[index] != expected[index] then wrong = wrong + 1 else ();
    wrong
}

def unsigned_mismatches :: i32 -> i32
fn unsigned_mismatches count = {
    let reference = Result.get (Gpu.request Gpu.CpuReference);
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let expected = Gpu.to_array (Gpu.map (ref reference) scramble (Gpu.init (ref reference) (count as i64) (\\index -> (index as i32u) * 2654435761i32u)));
    let actual = Gpu.to_array (Gpu.map (ref device) scramble (Gpu.init (ref device) (count as i64) (\\index -> (index as i32u) * 2654435761i32u)));
    let mut wrong = 0;
    for index in 0i64 ..= ((count as i64) - 1) do
        if actual[index] != expected[index] then wrong = wrong + 1 else ();
    wrong
}

def relaxed_mismatches :: i32 -> i32
fn relaxed_mismatches count = {
    let reference = Result.get (Gpu.request Gpu.CpuReference);
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let expected = Gpu.to_array (Gpu.map_relaxed (ref reference) poly (Gpu.init_relaxed (ref reference) (count as i64) sample));
    let actual = Gpu.to_array (Gpu.map_relaxed (ref device) poly (Gpu.init_relaxed (ref device) (count as i64) sample));
    let mut wrong = 0;
    for index in 0i64 ..= ((count as i64) - 1) do
        if near 0.00001 actual[index] expected[index] then () else wrong = wrong + 1;
    wrong
}

def threshold_mismatches :: i32 -> i32
fn threshold_mismatches count = {
    let reference = Result.get (Gpu.request Gpu.CpuReference);
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let expected = Gpu.to_array (Gpu.map_relaxed (ref reference) above (Gpu.init_relaxed (ref reference) (count as i64) sample));
    let actual = Gpu.to_array (Gpu.map_relaxed (ref device) above (Gpu.init_relaxed (ref device) (count as i64) sample));
    let mut wrong = 0;
    for index in 0i64 ..= ((count as i64) - 1) do
        if actual[index] != expected[index] then wrong = wrong + 1 else ();
    wrong
}

def sweep :: i32
fn sweep = {
    let counts = [0, 1, 3, 255, 256, 257, 1000, 4097, 70000];
    let mut wrong = 0;
    for position in 0i64 ..= 8i64 do
        wrong = wrong + strict_mismatches counts[position] + unsigned_mismatches counts[position] + relaxed_mismatches counts[position] + threshold_mismatches counts[position];
    wrong
}

def strict_float :: f32 -> f32
fn strict_float value = {
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let values = [value];
    let mapped = Gpu.map (ref device) (\\item -> item * item + item) (Gpu.from_array (ref device) (ref values));
    let result = Gpu.to_array mapped;
    result[0]
}
`;
// f16 lanes need the shader-f16 device feature, so the program that uses them is separate: its request is Unavailable
// on an adapter without the feature, which says nothing about the programs above.
const half = `def near :: f32 -> f32 -> f32 -> bool
fn near tolerance actual expected = Math.abs (actual - expected) <= tolerance * Math.abs expected

def sample :: i32 -> f32
fn sample index = (index as f32) * 0.015625 + 0.5

def half_sample :: i32 -> f16
fn half_sample index = ((index & 255) as f16) * 0.25f16 + 0.5f16

def half_square :: f16 -> f16
fn half_square value = value * value + value

def half_widen :: f16 -> f32
fn half_widen value = (value as f32) * 3.0 + 0.25

def half_narrow :: f32 -> f16
fn half_narrow value = (value * 0.5 + 0.25) as f16

def half_available :: bool
fn half_available = Result.is_ok (ref (Gpu.request Gpu.WebGpu))

def half_mismatches :: i32 -> i32
fn half_mismatches count = {
    let reference = Result.get (Gpu.request Gpu.CpuReference);
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let expected = Gpu.to_array (Gpu.map_relaxed (ref reference) half_square (Gpu.init_relaxed (ref reference) (count as i64) half_sample));
    let actual = Gpu.to_array (Gpu.map_relaxed (ref device) half_square (Gpu.init_relaxed (ref device) (count as i64) half_sample));
    let wide_expected = Gpu.to_array (Gpu.map_relaxed (ref reference) half_widen (Gpu.init_relaxed (ref reference) (count as i64) half_sample));
    let wide_actual = Gpu.to_array (Gpu.map_relaxed (ref device) half_widen (Gpu.init_relaxed (ref device) (count as i64) half_sample));
    let narrow_expected = Gpu.to_array (Gpu.map_relaxed (ref reference) half_narrow (Gpu.init_relaxed (ref reference) (count as i64) sample));
    let narrow_actual = Gpu.to_array (Gpu.map_relaxed (ref device) half_narrow (Gpu.init_relaxed (ref device) (count as i64) sample));
    let mut wrong = 0;
    for index in 0i64 ..= ((count as i64) - 1) do {
        if near 0.004 (actual[index] as f32) (expected[index] as f32) then () else wrong = wrong + 1;
        if near 0.000001 wide_actual[index] wide_expected[index] then () else wrong = wrong + 1;
        if near 0.002 (narrow_actual[index] as f32) (narrow_expected[index] as f32) then () else wrong = wrong + 1
    };
    wrong
}

def half_sweep :: i32
fn half_sweep = {
    let counts = [0, 1, 3, 255, 256, 257, 1000, 4097, 70000];
    let mut wrong = 0;
    for position in 0i64 ..= 8i64 do
        wrong = wrong + half_mismatches counts[position];
    wrong
}
`;
const nativeSources = {
  sweep: `${common}\nif available() then sweep() else -1\n`,
  strictFloat: `${common}\nstrict_float 3.0\n`,
  half: `${half}\nif half_available() then half_sweep() else -1\n`,
};
const wasmSource = `${common}
export def wasm_available :: bool
fn wasm_available = available()

export def wasm_sweep :: i32
fn wasm_sweep = if available() then sweep() else -1

export def wasm_strict_float :: f32 -> f32
fn wasm_strict_float value = strict_float value
`;
const wasmHalfSource = `${half}
export def wasm_half_sweep :: i32
fn wasm_half_sweep = if half_available() then half_sweep() else -1
`;
// Kernels that once produced WGSL that Tint and Naga reject: a mutable parameter (WGSL parameters are immutable) and
// an else-if chain at the deepest nesting that Tint accepts (62 arms; a 63rd arm is E1017 in a relaxed call, and a strict
// call has no kernel then). Their results are exact, so the device is compared bit for bit.
const arms = (count, literal) => Array.from({ length: count }, (_, arm) => `if value == ${literal(arm)} then ${literal(100 + arm)} else `).join("");
const shapes = `def bump :: i32 -> i32
fn bump mut x = { x = x + 1; x * 2 }

def bump_float :: f32 -> f32
fn bump_float mut x = { x = x * 2.0 + 1.0; x * 0.5 }

def chain62 :: i32 -> i32
fn chain62 value = ${arms(62, String)}0

def chain63 :: i32 -> i32
fn chain63 value = ${arms(63, String)}0

def sample :: i32 -> f32
fn sample index = (index as f32) * 0.015625 + 0.5

def shapes_available :: bool
fn shapes_available = Result.is_ok (ref (Gpu.request Gpu.WebGpu))

def shape_mismatches :: i32 -> i32
fn shape_mismatches count = {
    let reference = Result.get (Gpu.request Gpu.CpuReference);
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let expected = Gpu.to_array (Gpu.map (ref reference) bump (Gpu.init (ref reference) (count as i64) (\\index -> index * 3 - 7)));
    let actual = Gpu.to_array (Gpu.map (ref device) bump (Gpu.init (ref device) (count as i64) (\\index -> index * 3 - 7)));
    let chained = Gpu.to_array (Gpu.init (ref reference) (count as i64) chain62);
    let chain_actual = Gpu.to_array (Gpu.init (ref device) (count as i64) chain62);
    let floats = Gpu.to_array (Gpu.map_relaxed (ref reference) bump_float (Gpu.init_relaxed (ref reference) (count as i64) sample));
    let float_actual = Gpu.to_array (Gpu.map_relaxed (ref device) bump_float (Gpu.init_relaxed (ref device) (count as i64) sample));
    let mut wrong = 0;
    for index in 0i64 ..= ((count as i64) - 1) do {
        if actual[index] != expected[index] then wrong = wrong + 1 else ();
        if chain_actual[index] != chained[index] then wrong = wrong + 1 else ();
        if float_actual[index] != floats[index] then wrong = wrong + 1 else ()
    };
    wrong
}

def shapes_sweep :: i32
fn shapes_sweep = {
    let counts = [0, 1, 3, 255, 256, 257, 1000, 4097, 70000];
    let mut wrong = 0;
    for position in 0i64 ..= 8i64 do
        wrong = wrong + shape_mismatches counts[position];
    wrong
}

def deep63 :: i32
fn deep63 = {
    let device = Result.get (Gpu.request Gpu.WebGpu);
    let values = [5];
    let mapped = Gpu.map (ref device) chain63 (Gpu.from_array (ref device) (ref values));
    (Gpu.to_array mapped)[0]
}
`;
const shapeDispatches = { "0101": 24, "0201": 8, "0202": 8 };
const wasmShapesSource = `${shapes}
export def wasm_shapes_sweep :: i32
fn wasm_shapes_sweep = if shapes_available() then shapes_sweep() else -1

export def wasm_deep63 :: i32
fn wasm_deep63 = deep63()
`;
nativeSources.shapes = `${shapes}\nif shapes_available() then shapes_sweep() else -1\n`;
nativeSources.deep = `${shapes}\ndeep63()\n`;
// The largest call that a device with the default limits takes (65,535 workgroups of 256 invocations), and one lane more,
// which the runtime refuses with status 3 before it makes a buffer.
nativeSources.edge = "let device = Result.get (Gpu.request Gpu.WebGpu)\nlet values = Gpu.to_array (Gpu.init (ref device) 16776960 (\\index -> index * 2))\nvalues[16776959]\n";
nativeSources.over = "let device = Result.get (Gpu.request Gpu.WebGpu)\nlet values = Gpu.to_array (Gpu.init (ref device) 16776961 (\\index -> index * 2))\nvalues[16776960]\n";
// PR51 Phase 2 (D9): with 64x64 matmul tiles, default maxComputeWorkgroupsPerDimension = 65,535 admits
// n = 65,535 * 64 = 4,194,240 (16.77 MiB <= 128 MiB binding limit), while 4,194,241 traps on the device limit.
nativeSources.matmulEdge = "let device = Result.get (Gpu.request Gpu.WebGpu)\nlet a = Gpu.from_array (ref device) (ref [3])\nlet b = Gpu.from_array (ref device) (ref (Array.init 4194240 (\\index -> (index % 7) as i32)))\nlet out = Gpu.to_array (Gpu.matmul (ref device) 1 1 4194240 (ref a) (ref b))\nout[0] + out[4194239]\n";
nativeSources.matmulOver = "let device = Result.get (Gpu.request Gpu.WebGpu)\nlet a = Gpu.from_array (ref device) (ref [3])\nlet b = Gpu.from_array (ref device) (ref (Array.init 4194241 (\\index -> (index % 7) as i32)))\nlet out = Gpu.to_array (Gpu.matmul (ref device) 1 1 4194241 (ref a) (ref b))\nout[4194240]\n";

try {
  // ---- Native: the runtime of src/runtime/gpu.c loads wgpu-native at run time --------------------------------------
  const builds = {};
  for (const optimization of [0, 3]) {
    for (const [name, source] of Object.entries(nativeSources)) {
      if (optimization === 3 && name !== "sweep" && name !== "half" && name !== "shapes") continue;
      const path = project(`${name}-${optimization}`, source);
      const output = join(path, `program${executable}`);
      cli(["build", path, `-O${optimization}`, "-o", output]);
      builds[`${name}-${optimization}`] = output;
    }
  }
  const sweep = builds["sweep-0"];
  // The same program twice, the same IR: the kernels of the call sites are embedded deterministically.
  const first = join(directory, "first.ll");
  const second = join(directory, "second.ll");
  cli(["build", join(directory, "sweep-0"), "--emit", "llvm", "-o", first]);
  cli(["build", join(directory, "sweep-0"), "--emit", "llvm", "-o", second]);
  assert.deepEqual(readFileSync(first), readFileSync(second));
  assert.match(readFileSync(first, "utf8"), /tz\.gpu\.kernels/);

  // No library: the backend is disabled, so the program is told Unavailable and runs no kernel (no CPU substitute).
  const disabled = execute(sweep, [], { env: { TSUZURI_WEBGPU_LIBRARY: "", TSUZURI_GPU_DEBUG: "1" } });
  assert.equal(disabled.stdout.trim(), "-1");
  assert.match(disabled.stderr, /TSUZURI_WEBGPU_LIBRARY is empty; the backend is disabled/);
  const missing = execute(sweep, [], { env: { TSUZURI_WEBGPU_LIBRARY: join(directory, "no-such-library"), TSUZURI_GPU_DEBUG: "1" } });
  assert.equal(missing.stdout.trim(), "-1");
  assert.match(missing.stderr, /no WebGPU library \(wgpu-native\) could be loaded/);
  assert.equal(execute(sweep, [], { env: { TSUZURI_WEBGPU_LIBRARY: join(directory, "no-such-library") } }).stderr, "", "a failed open is silent without TSUZURI_GPU_DEBUG");
  // Any non-empty value turns the diagnostics on ("0" too), and an empty one does not: the Vulkan runtime reads it the same way.
  for (const value of ["0", "false"]) {
    assert.match(execute(sweep, [], { env: { TSUZURI_WEBGPU_LIBRARY: join(directory, "no-such-library"), TSUZURI_GPU_DEBUG: value } }).stderr, /no WebGPU library \(wgpu-native\) could be loaded/, `TSUZURI_GPU_DEBUG=${value}`);
  }
  assert.equal(execute(sweep, [], { env: { TSUZURI_WEBGPU_LIBRARY: join(directory, "no-such-library"), TSUZURI_GPU_DEBUG: "" } }).stderr, "", "an empty TSUZURI_GPU_DEBUG is off");
  assert.equal(execute(builds["half-0"], [], { env: { TSUZURI_WEBGPU_LIBRARY: "" } }).stdout.trim(), "-1");
  assert.equal(execute(builds["shapes-0"], [], { env: { TSUZURI_WEBGPU_LIBRARY: "" } }).stdout.trim(), "-1");
  // The embedded kernels of the shapes: a mutable parameter is a variable of the body, the 62-arm chain is embedded, and
  // the strict 63-arm call has no kernel (its last arm, 162, is in no embedded text).
  {
    const ir = join(directory, "shapes.ll");
    cli(["build", join(directory, "shapes-0"), "--emit", "llvm", "-o", ir]);
    const text = readFileSync(ir, "utf8");
    assert.match(text, /var local_\d+: i32 = param_\d+;/);
    assert.match(text, /var local_\d+: f32 = param_\d+;/);
    assert.ok(text.includes("bitcast<i32>(161u)") && !text.includes("bitcast<i32>(162u)"));
  }
  // A relaxed call with 63 arms is refused at compile time (E1017), like `--emit wgsl-relaxed`.
  const refused63 = project("deep-relaxed", `def chain :: f32 -> f32\nfn chain value = ${arms(63, number => `${number}.0`)}0.0\nlet device = Result.get (Gpu.request Gpu.WebGpu)\nlet values: [f32] = [1.0]\nGpu.to_array (Gpu.map_relaxed (ref device) chain (Gpu.from_array (ref device) (ref values)))\n`);
  assert.equal(JSON.parse(cli(["build", refused63, "--json", "-o", join(refused63, "never")], false).stderr).code, "E1017");

  // Libraries that are not wgpu-native 29 fail closed with a reason.
  if (windows) {
    notes.push("mock libraries skipped on Windows");
  } else {
    const extension = process.platform === "darwin" ? "dylib" : "so";
    const mock = (name, defines) => {
      const output = join(directory, `${name}.${extension}`);
      execute(clang, ["-shared", "-fPIC", ...defines, resolve("tests/gpu_runtime_mock.c"), "-o", output]);
      return output;
    };
    const environment = library => ({ TSUZURI_WEBGPU_LIBRARY: library, TSUZURI_GPU_DEBUG: "1" });
    const refused = (library, pattern) => {
      const result = execute(sweep, [], { env: environment(library) });
      assert.equal(result.stdout.trim(), "-1");
      assert.match(result.stderr, pattern);
    };
    refused(mock("older", ["-DMOCK_VERSION=0x1C000000u"]), /wgpu-native 28\.0\.0\.0 is not supported; the runtime needs major version 29/);
    refused(mock("newer", ["-DMOCK_VERSION=0x1E000000u"]), /wgpu-native 30\.0\.0\.0 is not supported/);
    refused(mock("other", ["-DMOCK_NO_VERSION"]), /the library has no wgpuGetVersion; only wgpu-native 29 is supported/);
    refused(mock("incomplete", ["-DMOCK_VERSION=0x1D000101u"]), /the library lacks wgpu/);
    // A build from source (Homebrew's wgpu-native) reports version 0: the user vouches for it by naming it. The
    // libraries that the runtime finds by itself are not trusted that way (see the host builds below).
    const unversioned = mock("unversioned", ["-DMOCK_VERSION=0u"]);
    refused(unversioned, /the library lacks wgpu/);

    // ---- The runtime driven directly: a C host (tests/gpu_runtime_host.c) built with src/runtime/gpu.c ---------------
    // The failures that a language program only sees as a trap show up here as statuses, and a process that wgpu-native
    // aborts shows as a failed run. TSUZURI_SANITIZE=1 builds the runtime, the host, and the fake with AddressSanitizer
    // and UBSan. NDEBUG is defined on every command line, as the bundled zig cc does from -O1 up: the C files undefine
    // it for their own assertions.
    const runtimeSource = resolve("src/runtime/gpu.c");
    const hostSource = resolve("tests/gpu_runtime_host.c");
    const sanitize = process.env.TSUZURI_SANITIZE === "1";
    const sanitizerEnv = sanitize ? { ASAN_OPTIONS: "detect_stack_use_after_return=1", UBSAN_OPTIONS: "halt_on_error=1:print_stacktrace=1" } : {};
    const compile = (output, sources, flags = []) => {
      execute(clang, [...sources, "-o", output, "-std=gnu11", "-Wall", "-DNDEBUG", ...(sanitize ? ["-fsanitize=address,undefined", "-fno-omit-frame-pointer", "-g"] : []), ...flags, "-lm", "-pthread", ...(process.platform === "linux" ? ["-ldl"] : [])]);
      return output;
    };
    const fake = compile(join(directory, `fake.${extension}`), [resolve("tests/gpu_runtime_fake.c")], ["-shared", "-fPIC", "-Wno-unused-function", "-Wno-unused-variable"]);
    // The runtime gives up on a device after a minute, which a test cannot wait for: this host builds it with 400 ms.
    const host = compile(join(directory, "host"), [hostSource, runtimeSource], ["-DTZ_WGPU_TIMEOUT_MS=400"]);
    const quiet = { TSUZURI_GPU_DEBUG: "", ...sanitizerEnv };
    const withFake = (injection = "") => ({ ...quiet, TSUZURI_WEBGPU_LIBRARY: fake, FAKE_WGPU: injection, FAKE_WGPU_REPORT: "1" });
    const alive = text => /^fake wgpu: alive (.*)$/m.exec(text)?.[1];
    const released = "instances=0 adapters=0 devices=0 queues=0 buffers=0 modules=0 pipelines=0 layouts=0 groups=0 encoders=0 passes=0 commands=0";
    for (const scenario of ["basic", "half", "failures", "limits", "matmul"]) {
      const result = execute(host, [scenario], { env: withFake(), timeout: 60000 });
      assert.match(result.stdout, new RegExp(`^${scenario}: ok$`, "m"));
      assert.equal(alive(result.stderr), released, `${scenario}: everything that the runtime made was released`);
    }
    for (const [scenario, injection] of [["matmul-shared", "max-shared=4096"], ["matmul-shared-zero", "max-shared=0"]]) {
      const result = execute(host, [scenario], { env: withFake(injection), timeout: 60000 });
      assert.match(result.stdout, new RegExp(`^${scenario}: ok$`, "m"));
      assert.match(result.stderr, /maxComputeWorkgroupStorageSize/);
      assert.equal(alive(result.stderr), released, `${scenario}: everything that the runtime made was released`);
    }
    // Faults, each in a process of its own. A call that fails ends with a status (4, or 3 over a limit), never with a
    // submit of an object that the library marked invalid (which aborts the process), and the next call fails or works
    // as the device allows. `recover` fails once and then works; `refuse` fails every time.
    const recover = ["run", "map", "300", "4", "map", "300", "0", "init", "300", "0"];
    const refuse = ["run", "map", "300", "4", "init", "300", "4", "map", "300", "4"];
    for (const [injection, args, reason] of [
      ["fail-buffer=1", recover, /the buffer could not be created/],
      ["fail-buffer=2", recover, /the buffer could not be created/],
      ["fail-buffer=3", recover, /the buffer could not be created/],
      ["fail-buffer=4", recover, /the buffer could not be created/],
      ["fail-bindgroup", refuse, /the bind group is invalid/],
      ["fail-pipeline", refuse, /the pipeline failed/],
      ["fail-finish", refuse, /the command buffer is invalid/],
      // The device is lost during the first call; the second never reaches the queue (a submit on a lost device panics).
      ["lose-device", ["run", "map", "300", "4", "map", "300", "4", "init", "10", "4"], /the device was lost/],
      // The device's limits, which are small here, and not the adapter's, which are large: the largest call is accepted.
      ["max-groups=40", ["run", "map", "10240", "0", "init", "10240", "0", "map", "10241", "3", "init", "10241", "3", "map", "300", "0"], /exceeds the device limit/],
      ["max-buffer=4096", ["run", "map", "1024", "0", "init", "1025", "3", "map", "1025", "3", "map", "300", "0"], /exceeds the device limit/],
    ]) {
      const result = execute(host, args, { env: withFake(injection), timeout: 60000 });
      assert.match(result.stdout, /^sequence: ok$/m, injection);
      assert.match(result.stderr, reason, injection);
      assert.equal(alive(result.stderr), released, `${injection}: everything that the runtime made was released`);
    }
    // A device that does not answer. A blocking poll cannot be given up on, so the runtime never makes one: the call
    // ends with status 4 after the timeout, the device is not asked again, and the process ends (the release of a stuck
    // device would wait for it).
    const stalled = execute(host, ["stall"], { env: withFake("stall-map"), timeout: 20000 });
    assert.match(stalled.stdout, /^stall: ok$/m);
    assert.match(stalled.stderr, /the device did not finish the kernel in time/);
    assert.match(stalled.stderr, /the device did not answer in time; it is not used again/);
    const unanswered = execute(host, ["open"], { env: withFake("stall-adapter"), success: false, timeout: 20000 });
    assert.equal(unanswered.status, 1, "an adapter that never answers is Unavailable");
    // The instance is released, which completes the request that was given up on: its callback finds no wait that it belongs to.
    assert.equal(alive(unanswered.stderr), released);

    // A library in the working directory is never loaded by default: dlopen of a bare name searches it on macOS, and the
    // initializers of a planted library would run in every program that asks for a device. Loading is seen by a file
    // that the library creates when it is loaded.
    const planted = join(directory, "planted");
    mkdirSync(planted);
    const marker = join(planted, "loaded");
    const bare = `libwgpu_native.${extension}`;
    execute(clang, ["-shared", "-fPIC", "-DMOCK_VERSION=0x1D000101u", "-DMOCK_MARKER", resolve("tests/gpu_runtime_mock.c"), "-o", join(planted, bare)]);
    const production = compile(join(directory, "host-production"), [hostSource, runtimeSource]);
    const searching = { ...quiet, TSUZURI_WEBGPU_LIBRARY: undefined, TSUZURI_GPU_DEBUG: "1", MOCK_LOAD_MARKER: marker };
    const ignored = execute(production, ["open"], { env: searching, cwd: planted, success: false });
    assert.ok(!existsSync(marker), `a library in the working directory was loaded: ${ignored.stderr}`);
    assert.ok([1, 2].includes(ignored.status), "the open ends as Unavailable or unsupported, whatever the machine has installed");
    // The same library, named explicitly, is loaded (the marker works), and an incomplete one is refused with a reason.
    const named = execute(production, ["open"], { env: { ...searching, TSUZURI_WEBGPU_LIBRARY: join(planted, bare) }, cwd: planted, success: false });
    assert.ok(existsSync(marker) && named.status === 2 && /the library lacks wgpu/.test(named.stderr), named.stderr);
    rmSync(marker);
    // A default candidate is an absolute path: a name without a directory is never handed to dlopen, also when a build
    // lists one (TZ_GPU_WGPU_DEFAULTS replaces the list).
    const relative = compile(join(directory, "host-relative"), [hostSource, runtimeSource], [`-DTZ_GPU_WGPU_DEFAULTS="${bare}"`]);
    const refusedName = execute(relative, ["open"], { env: searching, cwd: planted, success: false });
    assert.ok(!existsSync(marker), "a candidate without a directory was loaded");
    assert.equal(refusedName.status, 1);
    assert.match(refusedName.stderr, /no WebGPU library \(wgpu-native\) could be loaded/);
    // A library found by the search is not trusted to be wgpu-native 29 when it reports no version.
    const searched = compile(join(directory, "host-searched"), [hostSource, runtimeSource], [`-DTZ_GPU_WGPU_DEFAULTS="${unversioned}"`]);
    const found = execute(searched, ["open"], { env: { ...quiet, TSUZURI_WEBGPU_LIBRARY: undefined, TSUZURI_GPU_DEBUG: "1" }, success: false });
    assert.equal(found.status, 2);
    assert.match(found.stderr, /the library reports no version; set TSUZURI_WEBGPU_LIBRARY to use a build of wgpu-native 29/);
    // M12 Phase 1: on macOS, the Contents/Frameworks of the application bundle that holds the executable comes after
    // TSUZURI_WEBGPU_LIBRARY and before the defaults, which this host replaces with a path that does not exist, so a
    // library that the open reaches can only come from the bundle. Only a real path of the form
    // <…>.app/Contents/MacOS/<file> has such a candidate.
    if (process.platform === "darwin") {
      const bundled = compile(join(directory, "host-bundled"), [hostSource, runtimeSource], [`-DTZ_GPU_WGPU_DEFAULTS="${join(directory, "no-default", bare)}"`]);
      const marked = join(directory, `marked.${extension}`);
      execute(clang, ["-shared", "-fPIC", "-DMOCK_VERSION=0x1D000101u", "-DMOCK_MARKER", resolve("tests/gpu_runtime_mock.c"), "-o", marked]);
      const install = (bundle, library) => {
        const host = join(directory, bundle, "Contents", "MacOS", "host");
        mkdirSync(join(directory, bundle, "Contents", "MacOS"), { recursive: true });
        mkdirSync(join(directory, bundle, "Contents", "Frameworks"), { recursive: true });
        copyFileSync(bundled, host);
        chmodSync(host, 0o755);
        if (library) copyFileSync(library, join(directory, bundle, "Contents", "Frameworks", bare));
        return host;
      };
      const open = (host, extra = {}) => {
        if (existsSync(marker)) rmSync(marker);
        return execute(host, ["open"], { env: { ...searching, ...extra }, cwd: planted, success: false });
      };
      // The bundle's library is loaded (the marker), and it then fails like the named one: it lacks functions.
      const inBundle = open(install("W.app", marked));
      assert.ok(existsSync(marker) && inBundle.status === 2 && /the library lacks wgpu/.test(inBundle.stderr), `the bundle's library was not loaded: ${inBundle.stderr}`);
      // TSUZURI_WEBGPU_LIBRARY still comes first: the library it names is the one loaded, and an empty value disables the backend.
      const overridden = open(join(directory, "W.app", "Contents", "MacOS", "host"), { TSUZURI_WEBGPU_LIBRARY: unversioned });
      assert.ok(!existsSync(marker) && overridden.status === 2 && /the library lacks wgpu/.test(overridden.stderr), overridden.stderr);
      const disabled = open(join(directory, "W.app", "Contents", "MacOS", "host"), { TSUZURI_WEBGPU_LIBRARY: "" });
      assert.ok(!existsSync(marker) && disabled.status === 1 && /TSUZURI_WEBGPU_LIBRARY is empty/.test(disabled.stderr), disabled.stderr);
      // A library in the bundle that reports version 0 is not trusted either (D4), and the defaults are not tried after it.
      const zero = open(install("Z.app", unversioned));
      assert.equal(zero.status, 2);
      assert.match(zero.stderr, /the library reports no version; set TSUZURI_WEBGPU_LIBRARY to use a build of wgpu-native 29/);
      // A file there that does not load is reported with the reason of dlerror() under TSUZURI_GPU_DEBUG (D5), and only then.
      const broken = join(directory, `broken.${extension}`);
      writeFileSync(broken, "not a library\n");
      const brokenHost = install("B.app", broken);
      const refusedFile = open(brokenHost);
      assert.equal(refusedFile.status, 1);
      assert.match(refusedFile.stderr, new RegExp(`tsuzuri gpu: webgpu: \\S*B\\.app/Contents/Frameworks/${bare.replace(".", "\\.")} cannot be loaded: .+`));
      assert.doesNotMatch(open(brokenHost, { TSUZURI_GPU_DEBUG: "" }).stderr, /cannot be loaded/);
      // An executable outside a bundle has no candidate: neither the ../Frameworks next to its folder nor a Contents/MacOS
      // whose bundle does not end in .app.
      for (const [layout, frameworks] of [[join("plain", "bin", "host"), join("plain", "Frameworks")], [join("X.notapp", "Contents", "MacOS", "host"), join("X.notapp", "Contents", "Frameworks")]]) {
        mkdirSync(join(directory, layout, ".."), { recursive: true });
        mkdirSync(join(directory, frameworks), { recursive: true });
        copyFileSync(bundled, join(directory, layout));
        copyFileSync(marked, join(directory, frameworks, bare));
        const outside = open(join(directory, layout));
        assert.ok(!existsSync(marker), `${layout}: a library outside a bundle was loaded`);
        assert.equal(outside.status, 1, `${layout}: ${outside.stderr}`);
      }
      // A symbolic link to the executable of a bundle finds that bundle: the candidate comes from the real path.
      mkdirSync(join(directory, "link"));
      symlinkSync(join(directory, "W.app", "Contents", "MacOS", "host"), join(directory, "link", "host"));
      const linked = open(join(directory, "link", "host"));
      assert.ok(existsSync(marker) && linked.status === 2, `a link to the bundle's executable did not find the bundle: ${linked.stderr}`);
      rmSync(marker);
      notes.push("macOS: the WebGPU runtime loads wgpu-native from Contents/Frameworks of the executable's bundle before the defaults (through a symbolic link too), refuses version 0 there, reports a library there that does not load, and has no candidate outside a .app/Contents/MacOS");
    }
    notes.push("a C host drove the runtime against a fake wgpu-native: 10 injected faults end in statuses (no submit of an invalid object), a stalled device is given up on and not asked again, the limits come from the device, no library is loaded from the working directory");

    // A user call of the device-aware std functions would name a kernel of its own: they are private to the Gpu module.
    const forged = project("forged", "def negate :: i32 -> i32\nfn negate value = 0 - value\nlet device = Result.get (Gpu.request Gpu.WebGpu)\nlet values = [10, 20, 30]\nlet mapped = Gpu.map_on (ref device) negate (Gpu.from_array (ref device) (ref values)) 0\n(Gpu.to_array mapped)[0]\n");
    const refusal = JSON.parse(cli(["build", forged, "--json", "-o", join(forged, "never")], false).stderr);
    assert.equal(refusal.code, "E1022");
    assert.match(refusal.message, /private name 'Gpu\.map_on' is only visible inside module 'Gpu'/);

    // The lowering of Gpu.__run compares the lane kinds of the kernel that it was numbered with against the element types of
    // the call, and a kernel with other lanes is a call without a kernel: the host sizes its copies of the arrays by the
    // kinds, so a mismatch would read and write past them. The compiler numbers every call itself, so the descriptor is
    // patched here: the f16 output of the kernel becomes a 32-bit output, which is twice the size of what the call allocates.
    const lanes = project("lanes", "def half_index :: i32 -> f16\nfn half_index value = value as f16\nexport def half_length :: i32\nfn half_length = {\n    let device = Result.get (Gpu.request Gpu.WebGpu);\n    let values = Gpu.to_array (Gpu.init_relaxed (ref device) 4 half_index);\n    values.length as i32\n}\n");
    cli(["build", lanes, "--emit", "llvm", "-o", join(lanes, "intact.ll")]);
    const text = readFileSync(join(lanes, "intact.ll"), "utf8");
    // The descriptor is `{ flags, lanes, features, wgsl, wgsl_length, spirv, spirv_length, weight }` (F09 Phase 3 added the last
    // three); a program that names WebGPU only has no SPIR-V and no weight (null, 0, 0).
    const descriptor = /(\{ i32 \d+, i32 )769(, i32 \d+, ptr @tz\.gpu\.kernel\.0\.wgsl, i32 \d+, ptr null, i32 0, i32 0 \})/;
    assert.match(text, descriptor);
    writeFileSync(join(lanes, "patched.ll"), text.replace(descriptor, "$1257$2"));
    writeFileSync(join(lanes, "host.c"), "#include <stdint.h>\n#include <stdio.h>\nextern int32_t tz_half_length(void);\nint main(void) { printf(\"%d\\n\", (int)tz_half_length()); return 0; }\n");
    const runLanes = name => execute(compile(join(lanes, name), [join(lanes, `${name}.ll`), join(lanes, "host.c"), runtimeSource], ["-O0", "-Wno-override-module"]), [], { env: withFake(), success: false });
    const intact = runLanes("intact");
    assert.equal(intact.status, 0, intact.stderr);
    assert.equal(intact.stdout.trim(), "4");
    const patched = runLanes("patched");
    assert.notEqual(patched.status, 0, "the call with a kernel of other lanes trapped");
    assert.equal(patched.stdout, "");
    assert.match(patched.stderr, /this call has no WGSL kernel/);
    notes.push("a kernel whose lanes do not match the call's element types is never run, and Gpu.map_on and Gpu.init_on cannot be written by a user (E1022)");

    if (useGpu) {
      // The real wgpu-native (TSUZURI_WEBGPU_LIBRARY names it): the same scenarios, with a broken shader, a missing entry
      // point and a bind group that does not fit its layout, which wgpu-native only reports as errors, and the largest
      // call that a device with the default limits takes (65,535 workgroups of 256 invocations).
      const real = compile(join(directory, "host-real"), [hostSource, runtimeSource]);
      for (const scenario of ["basic", "half", "failures", "limits", "maximum"]) {
        const result = execute(real, [scenario], { env: quiet, timeout: 120000 });
        assert.match(result.stdout, new RegExp(`^${scenario}: (ok|skipped.*)$`, "m"), result.stderr);
      }
      notes.push("the C host ran against the real wgpu-native: a broken shader, a missing entry point and a bad bind group end in status 4 (twice each), 16,776,961 lanes end in status 3, and 16,776,960 lanes run");
    }
  }

  if (useGpu) {
    for (const optimization of [0, 3]) {
      const real = execute(builds[`sweep-${optimization}`], [], { env: { TSUZURI_GPU_DEBUG: "1" } });
      assert.equal(real.stdout.trim(), "0", `native -O${optimization}: ${real.stderr}`);
      assert.deepEqual(dispatched(real.stderr), sweepDispatches);
    }
    // A strict float kernel on a WebGPU device is never run (there is no silent CPU or relaxed run): it traps.
    const strict = execute(builds["strictFloat-0"], [], { success: false });
    assert.ok(trapped(strict));
    assert.equal(strict.stdout, "");
    assert.match(strict.stderr, /this call has no WGSL kernel: a strict Gpu\.map or Gpu\.init runs on a WebGPU device only with i32 or i32u lanes; use Gpu\.map_relaxed or Gpu\.init_relaxed for f32 or f16/);
    notes.push("native WebGPU dispatch matched the CPU reference (strict i32 and i32u bit for bit, relaxed f32 within 1e-5) at -O0 and -O3");
    // f16 lanes: the device is opened with shader-f16 or the request is Unavailable, with the reason.
    let halfRan = false;
    for (const optimization of [0, 3]) {
      const result = execute(builds[`half-${optimization}`], [], { env: { TSUZURI_GPU_DEBUG: "1" } });
      if (result.stdout.trim() === "-1") {
        assert.match(result.stderr, /the adapter lacks shader-f16/);
      } else {
        assert.equal(result.stdout.trim(), "0", `native f16 -O${optimization}: ${result.stderr}`);
        assert.deepEqual(dispatched(result.stderr), halfDispatches);
        halfRan = true;
      }
    }
    notes.push(halfRan ? "native f16 lanes (shader-f16) matched the CPU reference within 4 ulp" : "the native adapter lacks shader-f16, so the f16 request was Unavailable");
    // Kernels with a mutable parameter and 62 else-if arms (Tint's nesting limit) run on the device; a strict call with 63 arms has no kernel.
    for (const optimization of [0, 3]) {
      const result = execute(builds[`shapes-${optimization}`], [], { env: { TSUZURI_GPU_DEBUG: "1" } });
      assert.equal(result.stdout.trim(), "0", `native shapes -O${optimization}: ${result.stderr}`);
      assert.deepEqual(dispatched(result.stderr), shapeDispatches);
    }
    const deep = execute(builds["deep-0"], [], { success: false });
    assert.ok(trapped(deep));
    assert.equal(deep.stdout, "");
    assert.match(deep.stderr, /this call has no WGSL kernel/);
    notes.push("native kernels with a mutable parameter and 62 else-if arms matched the CPU reference bit for bit, and a strict call with 63 arms trapped");
    // The limits are the device's: the largest call runs, and one lane more is refused before any buffer is made (status 3,
    // which the program sees as a trap that says why).
    const edge = execute(builds["edge-0"], []);
    assert.equal(edge.stdout.trim(), String(16776959 * 2));
    const over = execute(builds["over-0"], [], { success: false });
    assert.ok(trapped(over));
    assert.equal(over.stdout, "");
    assert.match(over.stderr, /the number of lanes exceeds the device limit/);
    // PR51 Phase 2 (D9): 64x64 matmul limit boundary on real wgpu-native (4,194,240 succeeds, 4,194,241 traps).
    const matmulEdge = execute(builds["matmulEdge-0"], []);
    assert.equal(matmulEdge.stdout.trim(), String(3 * (4194239 % 7)));
    const matmulOver = execute(builds["matmulOver-0"], [], { success: false });
    assert.ok(trapped(matmulOver));
    assert.equal(matmulOver.stdout, "");
    assert.match(matmulOver.stderr, /matrix dimensions exceed the device limit/);
    notes.push("native Gpu.init (16,776,960/16,776,961) and Gpu.matmul 64x64 (4,194,240/4,194,241) limit boundaries verified on wgpu-native");
  } else {
    notes.push("native WebGPU dispatch not requested");
  }

  // ---- WASM: the default module has no imports; --wasm-feature webgpu adds exactly tsuzuri_gpu.open and run ---------
  const wasmProject = project("wasm", wasmSource);
  const wasmHalfProject = project("wasm-half", wasmHalfSource);
  const wasmShapesProject = project("wasm-shapes", wasmShapesSource);
  const modules = {};
  for (const optimization of [0, 3]) {
    const plain = join(wasmProject, `plain-${optimization}.wasm`);
    const opted = join(wasmProject, `webgpu-${optimization}.wasm`);
    const halved = join(wasmHalfProject, `webgpu-${optimization}.wasm`);
    const shaped = join(wasmShapesProject, `webgpu-${optimization}.wasm`);
    cli(["build", wasmProject, "--target", "wasm32", `-O${optimization}`, "-o", plain]);
    cli(["build", wasmProject, "--target", "wasm32", "--wasm-feature", "webgpu", `-O${optimization}`, "-o", opted]);
    cli(["build", wasmHalfProject, "--target", "wasm32", "--wasm-feature", "webgpu", `-O${optimization}`, "-o", halved]);
    cli(["build", wasmShapesProject, "--target", "wasm32", "--wasm-feature", "webgpu", `-O${optimization}`, "-o", shaped]);
    const unused = join(wasmProject, `unused-${optimization}.wasm`);
    const pure = project(`pure-${optimization}`, "export def double :: i32 -> i32\nfn double value = value * 2\n");
    cli(["build", pure, "--target", "wasm32", "--wasm-feature", "webgpu", `-O${optimization}`, "-o", unused]);
    assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(plain))), [], "the default WASM output of a program with a WebGPU request has no imports");
    assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(opted))).map(({ module, name, kind }) => `${module}.${name}:${kind}`).sort(), ["tsuzuri_gpu.open:function", "tsuzuri_gpu.run:function"]);
    assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(unused))), [], "a program with no GPU device adds no imports under the flag");
    modules[optimization] = { plain, opted, halved, shaped };
  }
  // Without the feature the request is Unavailable and the module runs on its own.
  for (const optimization of [0, 3]) {
    const { exports } = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(modules[optimization].plain)));
    assert.equal(exports.tz_wasm_available(), 0);
    assert.equal(exports.tz_wasm_sweep(), -1);
    assert.throws(() => exports.tz_wasm_strict_float(3), WebAssembly.RuntimeError, "Result.get of the Unavailable request traps; no kernel runs elsewhere");
  }

  // ---- JS WebGPU host matmul block compatibility & limits (runs on all Node versions, no JSPI required) ---------------
  {
    const wgsl16 = "var<workgroup> tile_a: array<i32, 256>;\nvar<workgroup> tile_b: array<i32, 256>;\n@compute @workgroup_size(16, 16, 1)\nfn matmul_main() {}\n";
    const wgsl64 = "var<workgroup> tile_a: array<vec4<i32>, 272>;\nvar<workgroup> tile_b: array<vec4<i32>, 256>;\n@compute @workgroup_size(16, 16, 1)\nfn matmul_main() {}\n";
    const dispatches = [];
    const hostRt = await createWebGpu(fakeProvider({ dispatches }));
    const program = await hostRt.prepareEntry(wgsl64, "matmul_main");
    const left = new Uint8Array(new Int32Array([1, 2, 3, 4, 5, 6]).buffer);
    const right = new Uint8Array(new Int32Array([7, 8, 9, 10, 11, 12]).buffer);
    // Legacy 16x16 (default block=16 when flags bit 2 is absent): m=33, n=17 -> gx=2, gy=3.
    const l33 = new Uint8Array(33 * 1 * 4);
    const r17 = new Uint8Array(1 * 17 * 4);
    await hostRt.runMatmul(program, 33, 1, 17, l33, r17, 4);
    assert.deepEqual(dispatches.at(-1), { x: 2, y: 3 }, "legacy block=16 grid");
    // New 64x64 (block=64 when flags bit 2 is set): m=130, n=193 -> gx=4, gy=3.
    const l130 = new Uint8Array(130 * 1 * 4);
    const r193 = new Uint8Array(1 * 193 * 4);
    await hostRt.runMatmul(program, 130, 1, 193, l130, r193, 4, 64);
    assert.deepEqual(dispatches.at(-1), { x: 4, y: 3 }, "block=64 grid");
    // Numerical check of matmul result through JS host.
    const out = new Int32Array((await hostRt.runMatmul(program, 2, 3, 2, left, right, 4, 64)).buffer);
    assert.deepEqual(Array.from(out), [58, 64, 139, 154]);
    // Limit boundaries with small maxGroups=2: block=16 allows n=32 and rejects n=33; block=64 allows n=128 and rejects n=129.
    await hostRt.close();
    const tightRt = await createWebGpu(fakeProvider({ maxGroups: 2 }));
    const tightProg = await tightRt.prepareEntry(wgsl64, "matmul_main");
    const one = new Uint8Array(new Int32Array([1]).buffer);
    await tightRt.runMatmul(tightProg, 1, 1, 32, one, new Uint8Array(32 * 4), 4, 16);
    await assert.rejects(tightRt.runMatmul(tightProg, 1, 1, 33, one, new Uint8Array(33 * 4), 4, 16), err => err?.cause === "limit");
    await tightRt.runMatmul(tightProg, 1, 1, 128, one, new Uint8Array(128 * 4), 4, 64);
    await assert.rejects(tightRt.runMatmul(tightProg, 1, 1, 129, one, new Uint8Array(129 * 4), 4, 64), err => err?.cause === "limit");
    await tightRt.close();
    // maxComputeWorkgroupStorageSize check: 4096 B rejects block=64 pipeline (8448 B) in createComputePipelineAsync
    // and checkMatmulLimits throws unsupported BEFORE pipeline creation; legacy 16x16 (2048 B) runs.
    const smallSharedRt = await createWebGpu(fakeProvider({ maxWorkgroupStorage: 4096 }));
    assert.throws(() => smallSharedRt.checkMatmulLimits(4, 64), err => err?.cause === "unsupported");
    await assert.rejects(smallSharedRt.prepareEntry(wgsl64, "matmul_main"), /maxComputeWorkgroupStorageSize/);
    const ssProg16 = await smallSharedRt.prepareEntry(wgsl16, "matmul_main");
    await smallSharedRt.runMatmul(ssProg16, 2, 3, 2, left, right, 4, 16);
    await assert.rejects(smallSharedRt.runMatmul(ssProg16, 2, 3, 2, left, right, 4, 64), err => err?.cause === "unsupported");
    await smallSharedRt.close();
    // maxComputeWorkgroupStorageSize = 0 rejects both block=16 and block=64, and maxComputeWorkgroupSizeY = 8 rejects matmul before pipeline creation.
    const zeroSharedRt = await createWebGpu(fakeProvider({ maxWorkgroupStorage: 0 }));
    assert.throws(() => zeroSharedRt.checkMatmulLimits(4, 16), err => err?.cause === "unsupported");
    assert.throws(() => zeroSharedRt.checkMatmulLimits(4, 64), err => err?.cause === "unsupported");
    await zeroSharedRt.close();
    const smallYRt = await createWebGpu(fakeProvider({ maxWorkgroupY: 8 }));
    assert.throws(() => smallYRt.checkMatmulLimits(4, 64), err => err?.cause === "unsupported");
    await assert.rejects(smallYRt.prepareEntry(wgsl64, "matmul_main"), /maxComputeWorkgroupSizeY/);
    await smallYRt.close();
    notes.push("JS WebGPU host verified legacy 16x16 and 64x64 matmul grids, limit boundaries, and pre-pipeline maxComputeWorkgroupStorageSize/SizeY checks");
  }

  if (typeof WebAssembly.Suspending !== "function") {
    notes.push("JSPI checks skipped (WebAssembly.Suspending needs Node.js 24 or newer)");
  } else {
    // The imports suspend the module while the host awaits the adapter: call the exports through WebAssembly.promising.
    const instantiate = (path, provider, debug = false) => {
      const host = createGpuImports(provider, () => instance.exports.memory, { debug });
      const module = new WebAssembly.Module(readFileSync(path));
      const instance = new WebAssembly.Instance(module, { tsuzuri_gpu: host.imports });
      return { host, call: name => WebAssembly.promising(instance.exports[name]) };
    };
    const capture = async action => {
      const original = console.error;
      const lines = [];
      console.error = (...parts) => lines.push(parts.join(" "));
      try { return { value: await action(), lines }; } catch (error) { return { error, lines }; } finally { console.error = original; }
    };
    const none = { requestAdapter: async () => null };
    for (const optimization of [0, 3]) {
      const { host, call } = instantiate(modules[optimization].opted, none);
      assert.equal(await call("tz_wasm_available")(), 0);
      assert.equal(await call("tz_wasm_sweep")(), -1);
      await assert.rejects(call("tz_wasm_strict_float")(3), WebAssembly.RuntimeError);
      await host.close();
      const halved = instantiate(modules[optimization].halved, none);
      assert.equal(await halved.call("tz_wasm_half_sweep")(), -1);
      await halved.host.close();
      const shaped = instantiate(modules[optimization].shaped, none);
      assert.equal(await shaped.call("tz_wasm_shapes_sweep")(), -1);
      await shaped.host.close();
    }
    // ---- Pointers above 2 GiB: a module with a large --wasm-max-memory passes them as negative i32 values ------------------
    {
      let memory;
      try { memory = new WebAssembly.Memory({ initial: 36000 }); } catch { /* the engine has no room for 2.2 GiB */ }
      if (!memory) {
        notes.push("the high-pointer checks were skipped (no room for 2.2 GiB of WebAssembly memory)");
      } else {
        const signed = address => address | 0;
        const text = new TextEncoder().encode("fn map_main() {}\nfn init_main() {}\n");
        const wgsl = 2 ** 31 + 4096;
        const output = 2 ** 31 + 65536;
        new Uint8Array(memory.buffer, wgsl, text.length).set(text);
        const host = createGpuImports(fakeProvider(), () => memory);
        assert.equal(await host.functions.open(1, 0), 0);
        const run = (count, address = output) => capture(() => host.functions.run(1, 1, 0, 0x0101, signed(wgsl), text.length, 0, 0, 0, BigInt(count), signed(address)));
        // The kernel text and the result lie above the signed range: the lanes arrive in the output.
        const high = await run(1000);
        assert.equal(high.value, 0, high.lines.join("\n"));
        assert.deepEqual(Array.from(new Int32Array(memory.buffer, output, 1000)), Array.from({ length: 1000 }, (_, index) => index));
        // A buffer that does not fit in the memory of the module is a failure (4), and a genuine limit is 3.
        const outside = await run(1000, memory.buffer.byteLength - 100);
        assert.equal(outside.value, 4);
        assert.match(outside.lines.join("\n"), /lies outside the memory of the module/);
        const limit = await run(100000000, 65536);
        assert.equal(limit.value, 3);
        assert.match(limit.lines.join("\n"), /exceeds the kernel or device limit/);
        await host.close();
        // A RangeError of another kind (here a failed allocation) is a failure, not a limit.
        const failing = createGpuImports(fakeProvider({ failOnBuffer: true }), () => memory);
        assert.equal(await failing.functions.open(1, 0), 0);
        const allocation = await capture(() => failing.functions.run(1, 1, 0, 0x0101, signed(wgsl), text.length, 0, 0, 0, 1000n, signed(output)));
        assert.equal(allocation.value, 4);
        assert.match(allocation.lines.join("\n"), /Array buffer allocation failed/);
        await failing.close();
        // Legacy 16x16 WGSL (flags=0) and 64x64 WGSL (flags=4) through createGpuImports().functions.run_matmul.
        const mmDispatches = [];
        const mmMem = new WebAssembly.Memory({ initial: 4 });
        const mmText16 = new TextEncoder().encode("var<workgroup> tile_a: array<i32, 256>;\nvar<workgroup> tile_b: array<i32, 256>;\n@compute @workgroup_size(16, 16, 1)\nfn matmul_main() {}\n");
        const mmText64 = new TextEncoder().encode("var<workgroup> tile_a: array<vec4<i32>, 272>;\nvar<workgroup> tile_b: array<vec4<i32>, 256>;\n@compute @workgroup_size(16, 16, 1)\nfn matmul_main() {}\n");
        new Uint8Array(mmMem.buffer, 64, mmText16.length).set(mmText16);
        new Uint8Array(mmMem.buffer, 8192, mmText64.length).set(mmText64);
        new Int32Array(mmMem.buffer, 256, 6).set([1, 2, 3, 4, 5, 6]);
        new Int32Array(mmMem.buffer, 512, 6).set([7, 8, 9, 10, 11, 12]);
        const mmHost = createGpuImports(fakeProvider({ dispatches: mmDispatches }), () => mmMem);
        assert.equal(await mmHost.functions.open(1, 0), 0);
        assert.equal(await mmHost.functions.run_matmul(1, 0, 0x010101, 64, mmText16.length, 0, 0, 33n, 1n, 17n, 256, 512, 1024), 0);
        assert.deepEqual(mmDispatches.at(-1), { x: 2, y: 3 }, "run_matmul flags=0 uses legacy 16x16 grid");
        assert.equal(await mmHost.functions.run_matmul(1, 4, 0x010101, 8192, mmText64.length, 0, 0, 2n, 3n, 2n, 256, 512, 1024), 0);
        assert.deepEqual(Array.from(new Int32Array(mmMem.buffer, 1024, 4)), [58, 64, 139, 154]);
        await mmHost.close();
        // Pre-pipeline limit checks must return status 2 (UNSUPPORTED) rather than rejecting in createComputePipelineAsync (status 4).
        const mmSmall = createGpuImports(fakeProvider({ maxWorkgroupStorage: 4096 }), () => mmMem);
        assert.equal(await mmSmall.functions.open(1, 0), 0);
        assert.equal((await capture(() => mmSmall.functions.run_matmul(1, 4, 0x010101, 8192, mmText64.length, 0, 0, 2n, 3n, 2n, 256, 512, 1024))).value, 2);
        assert.equal(await mmSmall.functions.run_matmul(1, 0, 0x010101, 64, mmText16.length, 0, 0, 2n, 3n, 2n, 256, 512, 1024), 0);
        await mmSmall.close();
        const mmSmallY = createGpuImports(fakeProvider({ maxWorkgroupY: 8 }), () => mmMem);
        assert.equal(await mmSmallY.functions.open(1, 0), 0);
        assert.equal((await capture(() => mmSmallY.functions.run_matmul(1, 4, 0x010101, 8192, mmText64.length, 0, 0, 2n, 3n, 2n, 256, 512, 1024))).value, 2);
        await mmSmallY.close();
        notes.push("the WASM host reads pointers above 2 GiB as unsigned, reports a buffer outside the memory as a failure (4), and only a real limit as status 3");
      }
      // The same in a real module: a 2.4 GB array moves the heap above 2 GiB, so the result of Gpu.init lies there.
      if (totalmem() >= 12 * 2 ** 30) {
        const highProject = project("wasm-high", "export def wasm_high :: i32\nfn wasm_high = {\n    let device = Result.get (Gpu.request Gpu.WebGpu);\n    let filler = Array.init 600000000 (\\index -> (index as i32) * 7);\n    let values = Gpu.to_array (Gpu.init (ref device) 1000 (\\index -> index));\n    values[999] + filler[(values[1] as i64)]\n}\n");
        const highModule = join(highProject, "high.wasm");
        cli(["build", highProject, "--target", "wasm32", "--wasm-feature", "webgpu", "--wasm-max-memory", "3500MiB", "-O3", "-o", highModule]);
        const { host, call } = instantiate(highModule, fakeProvider());
        const result = await capture(() => call("tz_wasm_high")());
        assert.equal(result.value, 999 + 7, `${result.error ?? ""}\n${result.lines.join("\n")}`);
        await host.close();
        notes.push("a WASM module with a 2.4 GB array ran Gpu.init above 2 GiB");
      } else {
        notes.push("the 2.4 GB array test was skipped (less than 12 GiB of memory)");
      }
    }
    if (useGpu) {
      const binding = await import(process.env.TSUZURI_WEBGPU_MODULE ?? pathToFileURL(resolve("target/webgpu-runtime/node_modules/webgpu/index.js")).href);
      Object.assign(globalThis, binding.globals);
      let halfRan = false;
      for (const optimization of [0, 3]) {
        const provider = binding.create(process.platform === "darwin" ? ["backend=metal"] : []);
        const { host, call } = instantiate(modules[optimization].opted, provider, true);
        assert.equal(await call("tz_wasm_available")(), 1);
        const swept = await capture(() => call("tz_wasm_sweep")());
        assert.equal(swept.value, 0, `WASM -O${optimization}: ${swept.error ?? ""}`);
        assert.deepEqual(dispatched(swept.lines.map(line => `${line}\n`).join("")), sweepDispatches);
        const strict = await capture(() => call("tz_wasm_strict_float")(3));
        assert.ok(strict.error instanceof WebAssembly.RuntimeError);
        assert.match(strict.lines.join("\n"), /this call has no WGSL kernel: a strict Gpu\.map or Gpu\.init runs on a WebGPU device only with i32 or i32u lanes/);
        await host.close();
        const halved = instantiate(modules[optimization].halved, binding.create(process.platform === "darwin" ? ["backend=metal"] : []), true);
        const result = await capture(() => halved.call("tz_wasm_half_sweep")());
        if (result.value === -1) {
          assert.match(result.lines.join("\n"), /lacks the required feature shader-f16/);
        } else {
          assert.equal(result.value, 0, `WASM f16 -O${optimization}: ${result.error ?? ""}`);
          assert.deepEqual(dispatched(result.lines.map(line => `${line}\n`).join("")), halfDispatches);
          halfRan = true;
        }
        await halved.host.close();
        // The shapes: a mutable parameter and 62 else-if arms run on Dawn bit for bit, and the strict call with 63 arms traps.
        const shaped = instantiate(modules[optimization].shaped, binding.create(process.platform === "darwin" ? ["backend=metal"] : []), true);
        const sweptShapes = await capture(() => shaped.call("tz_wasm_shapes_sweep")());
        assert.equal(sweptShapes.value, 0, `WASM shapes -O${optimization}: ${sweptShapes.error ?? ""}\n${sweptShapes.lines.join("\n")}`);
        assert.deepEqual(dispatched(sweptShapes.lines.map(line => `${line}\n`).join("")), shapeDispatches);
        const deep = await capture(() => shaped.call("tz_wasm_deep63")());
        assert.ok(deep.error instanceof WebAssembly.RuntimeError);
        assert.match(deep.lines.join("\n"), /this call has no WGSL kernel/);
        await shaped.host.close();
      }
      notes.push("WASM WebGPU dispatch under JSPI matched the CPU reference at -O0 and -O3");
      notes.push("WASM kernels with a mutable parameter and 62 else-if arms matched the CPU reference bit for bit");
      notes.push(halfRan ? "WASM f16 lanes (shader-f16) matched the CPU reference within 4 ulp" : "the WASM adapter lacks shader-f16, so the f16 request was Unavailable");
    } else {
      notes.push("WASM WebGPU dispatch not requested");
    }
    notes.push("WASM imports ran under JSPI");
  }
  console.log(`GPU phase 2: device-aware kernels embedded deterministically, Unavailable without a library or with a wrong one, no imports without --wasm-feature webgpu; ${notes.join("; ")}`);
} finally {
  rmSync(directory, { recursive: true, force: true });
}
