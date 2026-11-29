// M23 Phase 1: Objective-C object out-parameters (`ref mut Maybe<C>`) end to end on macOS. The
// fixture (tests/objc/out_params) is linked with a host compiled with ARC
// (tests/objc_out_params_host.m) that counts its objects between init and dealloc, and with
// Foundation. Every expected line is derived from those counts and from Foundation's documented
// error codes, never from the compiler under test. Every case also runs with NSZombieEnabled=YES,
// which turns a message to a freed object into a report on standard error.
//
// Usage: node tests/objc_out_params.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, "target", "debug", "tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
// The program is not under tests/fixtures/: the repository-wide tests build every fixture for
// their host, and this one reaches Objective-C, which only an Apple target has.
const fixture = join(root, "tests", "objc", "out_params");
const host = join(root, "tests", "objc_out_params_host.m");
const bundledClang =
  process.env.TSUZURI_BUNDLED_CLANG ?? join(root, "target", "toolchain", "bin", "tsuzuri-clang");

if (process.platform !== "darwin") {
  console.log("objc_out_params: skipped (the Objective-C runtime needs macOS)");
  process.exit(0);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: "utf8", timeout: 300_000, ...options });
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

// A clang that is not Apple's (Homebrew's, the bundled toolchain's) needs the SDK named.
const sdk = run("xcrun", ["--show-sdk-path"]);
const sysroot = sdk.status === 0 ? ["-isysroot", sdk.stdout.trim()] : [];

// What each case prints, from the host's counts. The cases that end in "<tag> <held> <after>"
// read the place after the autorelease pool that held what the callee wrote: its object's tag,
// the live count while the place holds it, and the count once the place is dropped.
// - `fail_then_drain`: the call fails (`false`) and the written object is alive inside the pool;
//   after the pool the place alone holds it (1) and its drop frees it (0).
// - `succeed_keeps`: a call that writes nothing leaves the object of tag 3 in the place.
// - `peek`: the callee reads the object that the place held before the call (5), and nil (0).
// - `replace`: two objects inside the pool (the first is still autoreleased), one after it.
// - `write_nil`: a written nil makes the place `None` and releases its object.
// - `in_tzroutine`: the scheduler's pool of the run is popped when the tzroutine yields; the place
//   still answers with tag 9, and nothing is left once it is dropped.
// - `foundation`: `contentsOfDirectoryAtPath:error:` of a missing directory returns nil with
//   NSFileReadNoSuchFileError (260); `writeToFile:atomically:encoding:error:` fails with
//   NSFileNoSuchFileError (4).
// - `json`: `JSONObjectWithData:options:error:` of `{oops` returns nil with 3840.
const expected = {
  fail_then_drain: "false 1 7 1 0",
  succeed_keeps: "true 3 3 1 0",
  peek: "5 0 5 1 0",
  replace: "2 2 1 0",
  write_nil: "true 0 0 0",
  in_tzroutine: "9 0",
  foundation: "true false 260 4",
  json: "true 3840",
};
// The cases that run both through the C functions and through the class methods.
const both = ["fail_then_drain", "succeed_keeps", "peek", "replace", "write_nil", "in_tzroutine"];

const scratch = mkdtempSync(join(tmpdir(), "tsuzuri-m23-"));
const env = { ...process.env, TSUZURI_CACHE_DIR: "", TSUZURI_MAXPROCS: "4" };
const zombies = { ...env, NSZombieEnabled: "YES" };
let ran = 0;

function cases(executable, label) {
  for (const [name, line] of Object.entries(expected)) {
    for (const via of both.includes(name) ? ["c", "m"] : ["c"]) {
      for (const [mode, runEnv] of [["", env], [" with zombies", zombies]]) {
        const result = must(executable, [name, via], { env: runEnv });
        assert.equal(result.stdout, `${line}\n`, `${name} ${via} ${label}${mode}`);
        assert.doesNotMatch(result.stderr, /deallocated instance/, `${name} ${via} ${label}${mode}`);
        assert.equal(result.stderr, "", `${name} ${via} ${label}${mode}`);
        ran += 1;
      }
    }
  }
}

try {
  const hostObject = join(scratch, "host.o");
  must(clang, ["-fobjc-arc", "-O2", "-mmacosx-version-min=12.0", ...sysroot, "-c", host, "-o", hostObject]);
  const link = ["--link", hostObject, "--framework", "Foundation"];
  for (const optimization of ["-O0", "-O3"]) {
    const executable = join(scratch, `out_params${optimization}`);
    // No `-l objc`: the driver adds it for an Objective-C image.
    must(compiler, ["build", fixture, optimization, "--trap-info", ...link, "-o", executable], { env });
    cases(executable, `at ${optimization}`);
    // The writeback calls libobjc's objc_storeStrong.
    assert.match(must("nm", ["-u", executable]).stdout, /_objc_storeStrong/, `symbols at ${optimization}`);
    ran += 1;
  }

  // The bundled toolchain (zig as the linker driver, with lld) links the same program.
  if (existsSync(bundledClang)) {
    const executable = join(scratch, "out_params-bundled");
    must(compiler, ["build", fixture, "-O3", ...link, "-o", executable], {
      env: { ...env, TSUZURI_CLANG: bundledClang },
    });
    cases(executable, "bundled");
  } else {
    console.log(`objc_out_params: the bundled toolchain link is skipped (${bundledClang} is missing)`);
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
console.log(`objc_out_params: ok (${ran} checks)`);
