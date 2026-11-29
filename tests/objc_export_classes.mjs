// M03 Phase 1 + Phase 2: Objective-C classes defined in Tsuzuri, end to end on macOS.
//
// Usage: node tests/objc_export_classes.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target", "debug", "tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const fixture = join(root, "tests", "objc", "export_classes");
const host = join(root, "tests", "objc_export_classes_host.m");
const bundledClang =
  process.env.TSUZURI_BUNDLED_CLANG ?? join(root, "target", "toolchain", "bin", "tsuzuri-clang");

if (process.platform !== "darwin" || process.arch !== "arm64") {
  console.log("objc_export_classes: skipped (Objective-C export classes need an arm64 Mac)");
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
  counter: "42 true",
  invoke: "1",
  conforms: "10",
  super: "true true false",
  object_result: "1 0",
  stale: "-101 -101",
  wrong_thread: "-103 20",
  reentry: "-104 15",
  by_name: "-101",
  blocking: "25 25 300",
  encoding: "7",
  appkit: "1 true 20",
};

const scratch = mkdtempSync(join(tmpdir(), "tsuzuri-m03-export-"));
const env = { ...process.env, TSUZURI_CACHE_DIR: "", TSUZURI_MAXPROCS: "4" };
let ran = 0;

function runCases(executable, label) {
  for (const [name, line] of Object.entries(expected)) {
    // Wrap AppKit/runtime invocations in a bounded 15s alarm per M03 test plan.
    const result = must("perl", ["-e", "alarm 15; exec @ARGV", executable, name], { env });
    assert.equal(result.stdout, `${line}\n`, `${name} ${label}\nstderr:\n${result.stderr}`);
    assert.doesNotMatch(result.stderr, /objc\[/, `${name} ${label}`);
    ran += 1;
  }

  // W12 after-main check: calling an exported class IMP after `main` returned traps cleanly.
  const afterMain = run("perl", ["-e", "alarm 15; exec @ARGV", executable, "after_main"], { env });
  assert.notEqual(afterMain.status, 0, `after_main ${label}`);
  assert.match(
    afterMain.stderr,
    /Tsuzuri runtime: a callback was called after main returned/,
    `after_main ${label}`,
  );
  ran += 1;

  // M09 `@main` check: calling `extern class export main TzCanvasView` off the main thread traps.
  const wrongMain = run("perl", ["-e", "alarm 15; exec @ARGV", executable, "main_wrong_thread"], { env });
  assert.notEqual(wrongMain.status, 0, `main_wrong_thread ${label}`);
  assert.match(
    wrongMain.stderr,
    /Tsuzuri runtime: a callback that uses main-thread handles was called on another thread/,
    `main_wrong_thread ${label}`,
  );
  ran += 1;
}

try {
  const hostObject = join(scratch, "host.o");
  must(clang, ["-fobjc-arc", "-O2", "-mmacosx-version-min=12.0", ...sysroot, "-c", host, "-o", hostObject]);
  const link = ["--link", hostObject, "--framework", "Foundation", "--framework", "AppKit"];

  for (const optimization of ["-O0", "-O3"]) {
    const executable = join(scratch, `export${optimization}`);
    must(compiler, ["build", fixture, optimization, "--trap-info", ...link, "-o", executable], { env });
    runCases(executable, `at ${optimization}`);
  }

  // Duplicate runtime class registration traps at load time with a clear stderr message.
  const dupSource = join(scratch, "dup.m");
  writeFileSync(
    dupSource,
    "#import <Foundation/Foundation.h>\n@interface TzCounter : NSObject\n@end\n@implementation TzCounter\n@end\n",
  );
  const dupObject = join(scratch, "dup.o");
  must(clang, ["-fobjc-arc", "-O2", "-mmacosx-version-min=12.0", ...sysroot, "-c", dupSource, "-o", dupObject]);
  const dupExe = join(scratch, "export-dup");
  must(
    compiler,
    ["build", fixture, "-O0", "--link", dupObject, ...link, "-o", dupExe],
    { env },
  );
  const dupRes = run("perl", ["-e", "alarm 15; exec @ARGV", dupExe, "counter"], { env });
  assert.notEqual(dupRes.status, 0, "duplicate class must trap");
  assert.match(
    dupRes.stderr,
    /Tsuzuri runtime: the Objective-C class 'TzCounter' is already registered; give the extern class export a unique runtime name/,
  );
  ran += 1;

  // Bundled toolchain (zig as linker driver) builds and passes all cases as well.
  if (existsSync(bundledClang)) {
    const bundledExe = join(scratch, "export-bundled");
    must(compiler, ["build", fixture, "-O3", ...link, "-o", bundledExe], {
      env: { ...env, TSUZURI_CLANG: bundledClang },
    });
    runCases(bundledExe, "bundled");
  } else {
    console.log(`objc_export_classes: bundled toolchain link skipped (${bundledClang} is missing)`);
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}

console.log(`objc_export_classes: ok (${ran} checks)`);
