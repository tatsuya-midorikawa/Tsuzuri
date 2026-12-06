// Presenting Gpu pixels to a CAMetalLayer (M12 Phase 2): the runtime driven by an Objective-C host
// (tests/gpu_present_host.m) against a layer in no window, with the pixels read back from the drawables, and the
// language (Gpu.surface, Gpu.resize, Gpu.present) on the same kind of layer, for Vulkan (MoltenVK) and WebGPU
// (wgpu-native). The target errors and the IR of a program that does not present run everywhere.
//
//   node tests/gpu_present.mjs [target/release/tsuzuri]
//
// A device check that cannot run (not macOS, no Vulkan implementation, no wgpu-native) prints SKIPPED with the reason;
// TSUZURI_REQUIRE_GPU_PRESENT=1 turns such a skip into a failure. TSUZURI_SANITIZE=1 builds the host and the runtime with
// AddressSanitizer and UBSan. Homebrew's wgpu-native reports version 0, which the runtime accepts only when
// TSUZURI_WEBGPU_LIBRARY names it: the suite names the first library it finds (or the one the variable already names).
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

const root = resolve(import.meta.dirname, "..");
const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const directory = mkdtempSync(join(tmpdir(), "tsuzuri-gpu-present-"));
const mac = process.platform === "darwin";
const skips = [];
let passed = 0;
let failed = 0;

function execute(program, args, { env = {}, success = true, cwd } = {}) {
  const merged = { ...process.env, ...env };
  for (const key of Object.keys(merged)) if (merged[key] === undefined) delete merged[key];
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 300000, maxBuffer: 16 * 1024 * 1024, env: merged, cwd });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
function check(name, body) {
  try {
    body();
    passed++;
    console.log(`ok ${name}`);
  } catch (error) {
    failed++;
    console.log(`FAILED ${name}\n${error.stack ?? error}`);
  }
}
function skip(name, reason) {
  console.log(`SKIPPED ${name}: ${reason}`);
  skips.push(`${name}: ${reason}`);
  if (process.env.TSUZURI_REQUIRE_GPU_PRESENT) {
    console.log(`FAILED ${name}: TSUZURI_REQUIRE_GPU_PRESENT is set but the check was skipped`);
    failed++;
  }
}
const project = (name, source) => {
  const path = join(directory, name);
  mkdirSync(path, { recursive: true });
  writeFileSync(join(path, "Main.tz"), source);
  return path;
};

// ---- the language: one program per backend and case ----
const declarations = `@c_layout
record CGPoint { x: f64, y: f64 }

@c_layout
record CGSize { width: f64, height: f64 }

@c_layout
record CGRect { origin: CGPoint, size: CGSize }

@trusted
extern class NSObject : ObjC.Object {
    class "new" make :: unit -> Self
}

// The real superclass is CALayer; the members are declared here, where the program calls them.
@trusted
@link(framework = "QuartzCore")
extern class CAMetalLayer : NSObject {
    class layer :: unit -> Self
    "setFrame:" set_frame :: CGRect -> unit
    "setContentsScale:" set_contents_scale :: f64 -> unit
}

// MoltenVK reports a present to bounds of another size than the surface as suboptimal (Unavailable): a layer as a view
// holds it, at scale 1, has the surface's size.
def sized :: f64 -> f64 -> CAMetalLayer
fn sized width height =
    let layer = CAMetalLayer.layer ()
    CAMetalLayer.set_contents_scale (ref layer) 1.0
    CAMetalLayer.set_frame (ref layer) (CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: width, height: height } })
    layer
`;
const program = (backend, body) => `${declarations}
def main :: unit -> i32 = \\() ->
    match Gpu.request Gpu.${backend} with
    | Result.Error Gpu.Unavailable -> 99
    | Result.Ok device -> {
${body}
    }
`;
// Presents three frames of 4 x 2, resizes to 3 x 3 and presents once more; the exit code says which step failed.
const flow = `        let layer = sized 4.0 2.0;
        match Gpu.surface (ref device) 4 2 (ObjC.upcast (ref layer)) with
        | Result.Error Gpu.Unavailable -> 98
        | Result.Ok made -> {
            let mut surface = made;
            let first = Gpu.from_array (ref device) [0xFF0000FFi32u, 0xFF00FF00i32u, 0xFFFF0000i32u, 0x80808080i32u, 0xFFFFFFFFi32u, 0xFF000000i32u, 0x01020304i32u, 0xFEDCBA98i32u];
            let a = Result.is_ok (ref (Gpu.present (ref first) (ref mut surface)));
            let b = Result.is_ok (ref (Gpu.present (ref first) (ref mut surface)));
            let c = Result.is_ok (ref (Gpu.present (ref first) (ref mut surface)));
            CAMetalLayer.set_frame (ref layer) (CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: 3.0, height: 3.0 } });
            let resized = Result.is_ok (ref (Gpu.resize 3 3 (ref mut surface)));
            let nine = Gpu.from_array (ref device) [1i32u, 2i32u, 3i32u, 4i32u, 5i32u, 6i32u, 7i32u, 8i32u, 9i32u];
            let d = Result.is_ok (ref (Gpu.present (ref nine) (ref mut surface)));
            if !(a && b && c) then 1 elif !resized then 2 elif !d then 3 else 0
        }`;
const cpu = `        let layer = sized 4.0 2.0;
        match Gpu.surface (ref device) 4 2 (ObjC.upcast (ref layer)) with
        | Result.Ok _ -> 1
        | Result.Error Gpu.Unavailable -> 0`;
const notMetal = `        let object = NSObject.make ();
        match Gpu.surface (ref device) 4 2 (ObjC.upcast (ref object)) with
        | Result.Ok _ -> 1
        | Result.Error Gpu.Unavailable -> 2`;
const wrongCount = `        let layer = sized 4.0 2.0;
        match Gpu.surface (ref device) 4 2 (ObjC.upcast (ref layer)) with
        | Result.Error Gpu.Unavailable -> 98
        | Result.Ok made -> {
            let mut surface = made;
            let seven = Gpu.from_array (ref device) [1i32u, 2i32u, 3i32u, 4i32u, 5i32u, 6i32u, 7i32u];
            match Gpu.present (ref seven) (ref mut surface) with
            | Result.Ok _ -> 1
            | Result.Error Gpu.Unavailable -> 2
        }`;
const zeroSize = `        let layer = sized 4.0 2.0;
        match Gpu.surface (ref device) 0 2 (ObjC.upcast (ref layer)) with
        | Result.Ok _ -> 1
        | Result.Error Gpu.Unavailable -> 2`;

// ---- what does not need a device ----
const plain = project("plain", "def main :: unit -> i32 = \\() ->\n    match Gpu.request Gpu.Vulkan with\n    | Result.Ok device -> Array.sum (Gpu.to_array (Gpu.init device 4 (\\index -> index + 1)))\n    | Result.Error Gpu.Unavailable -> 99\n");
const presenting = project("presenting", program("Vulkan", flow));
check("a program that does not present has no surface marker, no surface function, and no Objective-C", () => {
  const ir = join(directory, "plain.ll");
  execute(compiler, ["build", plain, "--emit", "llvm", "-o", ir]);
  const text = readFileSync(ir, "utf8");
  assert.doesNotMatch(text, /tsuzuri-gpu: surface|tsuzuri_gpu_surface_|Objective-C Version/);
});
check("a program that presents carries the surface marker and calls the runtime's surface functions", () => {
  // The program makes its layer with Objective-C, which only an Apple target emits.
  const ir = join(directory, "presenting.ll");
  execute(compiler, ["build", presenting, "--target", "aarch64-apple-darwin", "--emit", "llvm", "-o", ir]);
  const text = readFileSync(ir, "utf8");
  assert.match(text, /^; tsuzuri-gpu: surface$/m);
  for (const name of ["create", "resize", "present", "release"]) assert.match(text, new RegExp(`declare \\S+ @tsuzuri_gpu_surface_${name}\\(`));
});
const fixture = join(root, "tests/fixtures/gpu_surface");
check("another native target is E2002 platform_unsupported_api, and --emit llvm builds", () => {
  const refused = execute(compiler, ["build", fixture, "--target", "x86_64-unknown-linux-gnu", "--json", "-o", join(directory, "linux")], { success: false });
  const error = JSON.parse(refused.stderr);
  assert.equal(error.code, "E2002");
  assert.equal(error.kind, "platform_unsupported_api");
  assert.match(error.message, /CAMetalLayer, which only macOS targets have/);
  execute(compiler, ["build", fixture, "--target", "x86_64-unknown-linux-gnu", "--emit", "llvm", "-o", join(directory, "linux.ll")]);
});
check("WebAssembly is E2000 wasm_gpu_surface_unsupported", () => {
  for (const target of ["wasm32", "wasm64"]) {
    const refused = execute(compiler, ["build", fixture, "--target", target, "--json", "-o", join(directory, `surface-${target}.wasm`)], { success: false });
    const error = JSON.parse(refused.stderr);
    assert.equal(error.code, "E2000", target);
    assert.equal(error.kind, "wasm_gpu_surface_unsupported", target);
  }
});
check("check accepts the surface functions on every target", () => {
  execute(compiler, ["check", fixture]);
});
check("a Gpu.Surface is never Copy, also in a program that does not call Gpu.surface", () => {
  const duplicate = project("duplicate", "def twice :: own Gpu.Surface -> (Gpu.Surface * Gpu.Surface)\nfn twice surface = (surface, surface)\n\ndef main :: unit -> i32 = \\() -> 0\n");
  const refused = execute(compiler, ["check", duplicate, "--json"], { success: false });
  assert.notEqual(refused.status, 0, "a surface was used twice");
  assert.match(refused.stderr, /moved|used after/i);
});
check("an unqualified Surface is never Copy either", () => {
  const duplicate = project("duplicate-unqualified", "def twice :: own Surface -> (Surface * Surface)\nfn twice surface = (surface, surface)\n\ndef main :: unit -> i32 = \\() -> 0\n");
  const refused = execute(compiler, ["check", duplicate, "--json"], { success: false });
  assert.notEqual(refused.status, 0, "an unqualified surface was used twice");
  assert.match(refused.stderr, /moved|used after/i);
});
check("a @no_alloc function cannot make, resize or present to a surface", () => {
  for (const call of ["Gpu.surface device 2 1 layer", "Gpu.resize 2 1 surface", "Gpu.present pixels surface"]) {
    const name = call.split(" ")[0].replace(".", "-");
    const source = `@no_alloc\ndef f :: ref Gpu.Device -> ref ObjC.Object -> ref mut Gpu.Surface -> ref Gpu.Buffer<i32u> -> i32\nfn f device layer surface pixels = { let _ = ${call}; 0 }\n\ndef main :: unit -> i32 = \\() -> 0\n`;
    const refused = execute(compiler, ["check", project(`no-alloc-${name}`, source), "--json"], { success: false });
    assert.notEqual(refused.status, 0, `${call} was accepted in a @no_alloc function`);
    assert.match(refused.stderr, /alloc/i, call);
  }
});
check("a shared borrow of a Gpu.Surface does not cross threads", () => {
  const shared = project("shared", "def share :: Sync<'a> => ref 'a -> i64 = \\_value -> 1\n\ndef peek :: ref Gpu.Surface -> i64 = \\surface -> share surface\n\ndef main :: unit -> i32 = \\() -> 0\n");
  const refused = execute(compiler, ["check", shared, "--json"], { success: false });
  assert.notEqual(refused.status, 0, "a shared borrow of a surface crossed threads");
  assert.match(refused.stderr, /can share only Sync values/);
});

// ---- the devices ----
const wgpu = [process.env.TSUZURI_WEBGPU_LIBRARY, "/opt/homebrew/lib/libwgpu_native.dylib", "/usr/local/lib/libwgpu_native.dylib"].find(path => path && existsSync(path));
const backends = [
  { name: "Vulkan", tag: 2, env: {} },
  { name: "WebGpu", tag: 1, env: wgpu ? { TSUZURI_WEBGPU_LIBRARY: wgpu } : undefined },
];
if (!mac) {
  skip("devices", "presenting to a CAMetalLayer needs macOS");
} else {
  const sanitize = process.env.TSUZURI_SANITIZE === "1" ? ["-fsanitize=address,undefined", "-fno-omit-frame-pointer"] : [];
  const runtime = join(directory, "runtime.c");
  writeFileSync(runtime, `#define TZ_GPU_SURFACE 1\n#define TZ_GPU_VULKAN 1\n#include "${join(root, "src/runtime/gpu-vulkan.c")}"\n#include "${join(root, "src/runtime/gpu.c")}"\n`);
  execute(clang, ["-std=gnu11", "-Wall", "-Wextra", "-Wno-unused-function", "-g", "-O1", ...sanitize, "-c", runtime, "-o", join(directory, "runtime.o")]);
  execute(clang, ["-fobjc-arc", "-Wall", "-g", "-O1", ...sanitize, "-c", join(root, "tests/gpu_present_host.m"), "-o", join(directory, "host.o")]);
  const host = join(directory, "host");
  execute(clang, ["-g", ...sanitize, join(directory, "host.o"), join(directory, "runtime.o"), "-framework", "Foundation", "-framework", "QuartzCore", "-framework", "Metal", "-o", host]);
  for (const backend of backends) {
    if (!backend.env) {
      skip(`${backend.name}: host`, "no wgpu-native was found (set TSUZURI_WEBGPU_LIBRARY)");
      continue;
    }
    const result = execute(host, [String(backend.tag)], { env: { ...backend.env, TSUZURI_GPU_DEBUG: undefined }, success: false });
    if (/^unavailable:/m.test(result.stdout)) {
      skip(`${backend.name}: host`, result.stdout.trim());
      continue;
    }
    check(`${backend.name}: host: three presents and a resize to a layer in no window, the pixels as given, and the failures`, () => {
      assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
      assert.match(result.stdout, /^summary: 0 failed$/m);
      // Every frame is read back from the drawable: the pixels arrive unconverted, in their order, top left first.
      for (const frame of ["pixels 0", "pixels 1", "pixels 2", "pixels after resize"]) assert.match(result.stdout, new RegExp(`^${frame}: ok$`, "m"));
    });
    const run = (name, body) => {
      const path = project(`${backend.name}-${name}`, program(backend.name, body));
      const executable = join(path, "program");
      execute(compiler, ["build", path, "-o", executable]);
      return execute(executable, [], { env: { ...backend.env, TSUZURI_GPU_DEBUG: undefined }, success: false });
    };
    check(`${backend.name}: language: Gpu.surface, three Gpu.present, Gpu.resize and one more Gpu.present`, () => {
      const result = run("flow", flow);
      assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
    });
    check(`${backend.name}: language: a layer that is not a CAMetalLayer traps`, () => {
      const result = run("not-metal", notMetal);
      assert.ok(result.status !== 0 && result.status !== 1 && result.status !== 2, `exit ${result.status}`);
      assert.match(result.stderr, /the layer is not a CAMetalLayer/);
    });
    check(`${backend.name}: language: a pixel count other than width * height traps`, () => {
      const result = run("wrong-count", wrongCount);
      assert.ok(result.status !== 0 && result.status !== 1 && result.status !== 2, `exit ${result.status}`);
      assert.match(result.stderr, /7 pixels for a surface of 4 x 2/);
    });
    check(`${backend.name}: language: a size below 1 traps`, () => {
      const result = run("zero", zeroSize);
      assert.ok(result.status !== 0 && result.status !== 1 && result.status !== 2, `exit ${result.status}`);
    });
  }
  check("tsuzuri test links the GPU runtime for a program whose only GPU function is the drop of a surface", () => {
    const path = project("release-only", "def consume :: own Gpu.Surface -> unit\nfn consume _surface = ()\n\ntest \"nothing else\" =\n    assert (1 + 1 == 2)\n");
    for (const optimization of ["-O0", "-O3"]) {
      const result = execute(compiler, ["test", path, optimization], { success: false });
      assert.equal(result.status, 0, `${optimization}\n${result.stdout}\n${result.stderr}`);
    }
  });
  check("CpuReference and Auto: Gpu.surface is Unavailable, and a layer that is not a CAMetalLayer traps there too", () => {
    for (const backend of ["CpuReference", "Auto"]) {
      const path = project(`cpu-${backend}`, program(backend, cpu));
      execute(compiler, ["build", path, "-o", join(path, "program")]);
      assert.equal(execute(join(path, "program"), [], { success: false }).status, 0, backend);
      const wrong = project(`cpu-not-metal-${backend}`, program(backend, notMetal));
      execute(compiler, ["build", wrong, "-o", join(wrong, "program")]);
      const trapped = execute(join(wrong, "program"), [], { success: false });
      assert.ok(trapped.status !== 0 && trapped.status !== 1 && trapped.status !== 2, `${backend}: exit ${trapped.status}`);
      assert.match(trapped.stderr, /the layer is not a CAMetalLayer/, backend);
    }
  });
}

console.log(`GPU present: ${passed} of ${passed + failed} checks passed, ${skips.length} skipped${skips.length ? ` (${skips.join("; ")})` : ""}`);
process.exit(failed === 0 ? 0 : 1);
