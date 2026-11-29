// M23 Phase 2: weak references to Objective-C objects (`ObjC.Weak<C>`) end to end on macOS. The
// fixture (tests/objc/weak) is linked with a host without ARC (tests/objc_weak_host.m) that counts
// its objects between init and dealloc, and with Foundation, and is built with
// `--allocator counting` so that it can count the boxes of its weak references. Every expected line
// is derived from those counts and from libobjc's documented behavior, never from the compiler
// under test. libobjc reports a corrupt table of weak locations with lines that start with
// `objc[`; no case may print one.
//
// Usage: node tests/objc_weak.mjs [path/to/tsuzuri]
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
const fixture = join(root, "tests", "objc", "weak");
const host = join(root, "tests", "objc_weak_host.m");
const bundledClang =
  process.env.TSUZURI_BUNDLED_CLANG ?? join(root, "target", "toolchain", "bin", "tsuzuri-clang");

if (process.platform !== "darwin") {
  console.log("objc_weak: skipped (the Objective-C runtime needs macOS)");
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

// What each case prints, from the host's counts and from `Alloc`:
// - `alive_then_dead`: the object answers with tag 1 while it lives, and the weak reference reads
//   `None` (0) once it is released; no object is left, every allocation is freed (the box was one:
//   `true`).
// - `moves`: 22 weak references to the object of tag 2 (in a record, 20 in a Vec that grew, one
//   through a function result) answer 44 while it lives and 0 after; nothing is left.
// - `copy`: the copy and the first answer with tag 3; the copy outlives the first; both read 0
//   once the object is released.
// - `immortal`: a tagged-pointer NSNumber and a constant NSString are never deallocated.
// - `sync_thread`: a tzroutine loads the weak reference to a `sync` class on its own thread.
// - `timer`: a timer that no run loop holds is deallocated with its last strong reference, and
//   releases its target (the probe that the program still holds, 1) then.
const expected = {
  alive_then_dead: "1 0 0 0 true",
  moves: "44 0 0 0",
  copy: "3 3 3 0 0 0",
  immortal: "true true",
  sync_thread: "4 0",
  timer: "true 1 0",
};

const scratch = mkdtempSync(join(tmpdir(), "tsuzuri-m23-weak-"));
const env = { ...process.env, TSUZURI_CACHE_DIR: "", TSUZURI_MAXPROCS: "4" };
let ran = 0;

function cases(executable, label) {
  for (const [name, line] of Object.entries(expected)) {
    const result = must(executable, [name], { env });
    assert.equal(result.stdout, `${line}\n`, `${name} ${label}`);
    assert.doesNotMatch(result.stderr, /objc\[/, `${name} ${label}`);
    assert.equal(result.stderr, "", `${name} ${label}`);
    ran += 1;
  }
  // A class that refuses weak references makes libobjc abort, as `__weak` does (D11).
  const refused = run(executable, ["refusing"], { env });
  assert.equal(refused.signal ?? refused.status, refused.signal ? "SIGABRT" : 134, `refusing ${label}`);
  assert.match(refused.stderr, /Cannot form weak reference to instance \(0x[0-9a-f]+\) of class TzNoWeak/, `refusing ${label}`);
  assert.equal(refused.stdout, "", `refusing ${label}`);
  ran += 1;
}

try {
  const hostObject = join(scratch, "host.o");
  must(clang, ["-fno-objc-arc", "-O2", "-mmacosx-version-min=12.0", ...sysroot, "-c", host, "-o", hostObject]);
  const link = ["--link", hostObject, "--framework", "Foundation"];
  for (const optimization of ["-O0", "-O3"]) {
    const executable = join(scratch, `weak${optimization}`);
    // No `-l objc`: the driver adds it for an Objective-C image.
    must(
      compiler,
      ["build", fixture, optimization, "--allocator", "counting", "--trap-info", ...link, "-o", executable],
      { env },
    );
    cases(executable, `at ${optimization}`);
    // The four functions of clang's `__weak` and nothing that would move a location.
    const symbols = must("nm", ["-u", executable]).stdout;
    for (const symbol of ["_objc_initWeak", "_objc_loadWeakRetained", "_objc_copyWeak", "_objc_destroyWeak"]) {
      assert.match(symbols, new RegExp(`^${symbol}$`, "m"), `${symbol} at ${optimization}`);
    }
    for (const symbol of ["_objc_moveWeak", "_objc_storeWeak", "_objc_loadWeak"]) {
      assert.doesNotMatch(symbols, new RegExp(`^${symbol}$`, "m"), `${symbol} at ${optimization}`);
    }
    ran += 1;
  }

  // The bundled toolchain (zig as the linker driver, with lld) links the same program.
  if (existsSync(bundledClang)) {
    const executable = join(scratch, "weak-bundled");
    must(compiler, ["build", fixture, "-O3", "--allocator", "counting", ...link, "-o", executable], {
      env: { ...env, TSUZURI_CLANG: bundledClang },
    });
    cases(executable, "bundled");
  } else {
    console.log(`objc_weak: the bundled toolchain link is skipped (${bundledClang} is missing)`);
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
console.log(`objc_weak: ok (${ran} checks)`);
