// M04 Phase 1 + Phase 2: Objective-C / Apple C Blocks, end to end on macOS.
//
// Usage: node tests/objc_blocks.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target", "debug", "tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const fixture = join(root, "tests", "objc", "blocks");
const host = join(root, "tests", "objc_blocks_host.m");
const bundledClang =
  process.env.TSUZURI_BUNDLED_CLANG ?? join(root, "target", "toolchain", "bin", "tsuzuri-clang");

if (process.platform !== "darwin" || process.arch !== "arm64") {
  console.log("objc_blocks: skipped (Objective-C Blocks need an arm64 Mac)");
  process.exit(0);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: "utf8", timeout: 60_000, ...options });
  if (result.error) throw result.error;
  return result;
}

function must(command, args, options = {}) {
  const result = run(command, args, options);
  assert.equal(
    result.status,
    0,
    `${command} ${args.join(" ")}\nstdout:\n${result.stdout}\nstderr:\n${result.stderr}`,
  );
  return result;
}

const sdk = run("xcrun", ["--show-sdk-path"]);
const sysroot = sdk.status === 0 ? ["-isysroot", sdk.stdout.trim()] : [];

const expected = {
  dispatch: "42",
  call_now: "3",
  worker: "-103 10",
  enumerate: "3 1",
  signature: "1",
  refcount: "2 4 6 4 true",
  bool_result: "10",
  blocking: "3 77",
  member: "2",
  completion: "84",
  returned: "42 0",
  call_received: "123 true 75",
};

const scratch = mkdtempSync(join(tmpdir(), "tsuzuri-m04-blocks-"));
const env = { ...process.env, TSUZURI_CACHE_DIR: "", TSUZURI_MAXPROCS: "4" };
let ran = 0;

function runCases(executable, label) {
  for (const [name, line] of Object.entries(expected)) {
    const result = must("perl", ["-e", "alarm 15; exec @ARGV", executable, name], { env });
    assert.equal(result.stdout, `${line}\n`, `${name} ${label}\nstderr:\n${result.stderr}`);
    assert.doesNotMatch(result.stderr, /objc\[/, `${name} ${label}`);
    ran += 1;
  }

  const afterMain = run("perl", ["-e", "alarm 15; exec @ARGV", executable, "after_main"], { env });
  assert.notEqual(afterMain.status, 0, `after_main ${label}`);
  assert.match(
    afterMain.stderr,
    /Tsuzuri runtime: a callback was called after main returned/,
    `after_main ${label}`,
  );
  ran += 1;
}

try {
  const hostObject = join(scratch, "host.o");
  must(clang, ["-fobjc-arc", "-O2", "-mmacosx-version-min=12.0", ...sysroot, "-c", host, "-o", hostObject]);
  const link = ["--link", hostObject, "--framework", "Foundation"];

  for (const optimization of ["-O0", "-O3"]) {
    const executable = join(scratch, `blocks${optimization}`);
    must(compiler, ["build", fixture, optimization, "--trap-info", ...link, "-o", executable], { env });
    runCases(executable, `at ${optimization}`);
  }

  if (existsSync(bundledClang)) {
    const bundledExe = join(scratch, "blocks-bundled");
    must(compiler, ["build", fixture, "-O3", ...link, "-o", bundledExe], {
      env: { ...env, TSUZURI_CLANG: bundledClang },
    });
    runCases(bundledExe, "bundled");
  } else {
    console.log(`objc_blocks: bundled toolchain link skipped (${bundledClang} is missing)`);
  }

  // GD27: programs with >= 64 emitted functions containing Block-only functions (create, dup_block,
  // drop) keep deterministic descriptors and declarations across thread counts without linking libobjc.
  const gd27One = join(scratch, "gd27-one");
  const gd27Dup = join(scratch, "gd27-dup");
  const gd27Two = join(scratch, "gd27-two");
  for (const dir of [gd27One, gd27Dup, gd27Two]) mkdirSync(dir);
  const progOne = `def add :: i64 -> i64 -> i64 = \\token n -> token + n
def through_block :: i64 -> i64 = \\n ->
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add n
    ObjC.call (ref block) 1
def main :: Array<string> -> i32 = \\_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{through_block age}"
    | None -> do! IO.puts "none"
    0
`;
  const progDup = `def add :: i64 -> i64 -> i64 = \\token n -> token + n
def clone_only :: ref ObjC.Block<(i64 -> i64)> -> ObjC.Block<(i64 -> i64)> = \\b -> ObjC.dup_block b
def drop_only :: own ObjC.Block<(i64 -> i64)> -> unit = \\_b -> ()
def main :: Array<string> -> i32 = \\_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add 41
    let copied = clone_only (ref block)
    let got = ObjC.call (ref copied) 1
    drop_only copied
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{age} {got}"
    | None -> do! IO.puts "none"
    0
`;
  const progTwo = `@trusted
extern class NSObject : ObjC.Object {
    class "new" make :: unit -> Self
    hash :: unit -> i64u
}
@trusted
extern "_Block_signature" def signature_f :: ref ObjC.Block<(f64 -> f64)> -> i64
@trusted
extern "_Block_signature" def signature_i :: ref ObjC.Block<(i64 -> i64)> -> i64
@trusted
extern "puts" def puts :: i64 -> i32
def half :: i64 -> f64 -> f64 = \\_token x -> x / 2.0
def add :: i64 -> i64 -> i64 = \\token n -> token + n
def first :: unit -> unit = \\() ->
    let object = NSObject.make ()
    let block: ObjC.Block<(f64 -> f64)> = ObjC.block half 0
    if NSObject.hash (ref object) > 0i64u then
        let _ = puts (signature_f (ref block))
        ()
def second :: unit -> unit = \\() ->
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add 1
    let _ = puts (signature_i (ref block))
    ()
def main :: Array<string> -> i32 = \\_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{age}"
    | None -> do! IO.puts "none"
    first ()
    second ()
    0
`;
  writeFileSync(join(gd27One, "Main.tz"), progOne);
  writeFileSync(join(gd27Dup, "Main.tz"), progDup);
  writeFileSync(join(gd27Two, "Main.tz"), progTwo);
  for (const [label, dir, expectedOut, checkNoObjc] of [
    ["one", gd27One, "42\n", true],
    ["dup", gd27Dup, "41 42\n", true],
    ["two", gd27Two, "41\nd16@?0d8\nq16@?0q8\n", false],
  ]) {
    const ir1 = join(scratch, `gd27-${label}-t1.ll`);
    const ir8 = join(scratch, `gd27-${label}-t8.ll`);
    must(compiler, ["build", dir, "--no-cache", "--emit", "llvm", "-O0", "-o", ir1], { env: { ...env, TSUZURI_THREADS: "1" } });
    must(compiler, ["build", dir, "--no-cache", "--emit", "llvm", "-O0", "-o", ir8], { env: { ...env, TSUZURI_THREADS: "8" } });
    assert.equal(readFileSync(ir8, "utf8"), readFileSync(ir1, "utf8"), `GD27 ${label} IR determinism`);
    ran += 1;
    for (const flags of [["-O0"], ["-O3"], ...(label === "one" ? [["-O0", "--backend", "fast"]] : [])]) {
      const exe = join(scratch, `gd27-${label}-${flags.join("")}`);
      const built = run(compiler, ["build", dir, "--no-cache", ...flags, "-o", exe], { env });
      if (flags[1] === "--backend" && /built without the fast backend|not available on/.test(built.stderr)) continue;
      assert.equal(built.status, 0, `${label} ${flags.join(" ")}\n${built.stderr}`);
      assert.equal(must(exe, [], { env }).stdout, expectedOut, `GD27 ${label} ${flags.join(" ")}`);
      if (checkNoObjc && flags[0] === "-O3") {
        assert.doesNotMatch(must("otool", ["-L", exe]).stdout, /libobjc/, `GD27 ${label} must not link libobjc`);
      }
      ran += 1;
    }
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}

console.log(`objc_blocks: ok (${ran} checks)`);
