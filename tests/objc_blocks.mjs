// M04 Phase 1 + Phase 2: Objective-C / Apple C Blocks, end to end on macOS.
//
// Usage: node tests/objc_blocks.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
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
} finally {
  rmSync(scratch, { recursive: true, force: true });
}

console.log(`objc_blocks: ok (${ran} checks)`);
