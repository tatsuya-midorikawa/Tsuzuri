import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(repository, "target/debug/tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isBundledClang = /tsuzuri-clang(?:\.exe)?$/i.test(clang);

function hostCompileFlags() {
  if (process.platform === "win32" && !isBundledClang) {
    const arch = process.arch === "arm64" ? "aarch64" : "x86_64";
    return [`--target=${arch}-pc-windows-msvc`, "-Wno-override-module", "-D_CRT_SECURE_NO_WARNINGS"];
  }
  return [];
}

function execute(program, args, success = true, extraEnv = null) {
  const result = spawnSync(program, args, {
    encoding: "utf8",
    timeout: 180_000,
    maxBuffer: 16 * 1024 * 1024,
    env: extraEnv ? { ...process.env, ...extraEnv } : process.env,
  });
  assert.ifError(result.error);
  if (success) {
    assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  }
  return result;
}

const root = mkdtempSync(join(tmpdir(), "tsuzuri-com-objects-"));
try {
  const fixture = join(repository, "tests/fixtures/com_objects");
  const hostSource = join(repository, "tests/com_objects_host.c");
  const objExt = process.platform === "win32" ? "obj" : "o";
  const hostObj = join(root, `host.${objExt}`);
  const hostCountingObj = join(root, `host-counting.${objExt}`);
  execute(clang, [...hostCompileFlags(), "-O1", "-c", hostSource, "-o", hostObj]);
  execute(clang, [...hostCompileFlags(), "-O1", "-DTZOBJ_COUNTING", "-c", hostSource, "-o", hostCountingObj]);

  const exeSuffix = process.platform === "win32" ? ".exe" : "";
  for (const opt of ["-O0", "-O3"]) {
    const exe = join(root, `com-obj${opt}${exeSuffix}`);
    execute(compiler, ["build", fixture, "--no-cache", opt, "--link", hostObj, "-o", exe]);
    const res = execute(exe, [], false, { TSUZURI_MAXPROCS: "1" });
    assert.equal(res.status, 42, `${opt} expected exit 42:\n${res.stdout}\n${res.stderr}`);

    // Counting build links `hostCountingObj`, whose atexit handler asserts `live == 0` and `allocs == frees > 0`.
    const countingExe = join(root, `com-obj-counting${opt}${exeSuffix}`);
    execute(compiler, [
      "build",
      fixture,
      "--no-cache",
      opt,
      "--allocator",
      "counting",
      "--link",
      hostCountingObj,
      "-o",
      countingExe,
    ]);
    const countRes = execute(countingExe, [], false, { TSUZURI_MAXPROCS: "1" });
    assert.equal(countRes.status, 42, `counting ${opt} expected exit 42:\n${countRes.stdout}\n${countRes.stderr}`);
    console.log(`com objects (Phases 1-3): native ${opt} + counting (live == 0) passed`);
  }

  // `--trap-mode return` must keep COM vtable entries free of hidden `%tz.context` parameters.
  const trapRetDir = join(root, "trap-ret");
  mkdirSync(trapRetDir, { recursive: true });
  writeFileSync(
    join(trapRetDir, "Main.tz"),
    [
      "@trusted",
      'extern interface IEmpty : Com.IUnknown "11111111-2222-3333-4444-555555555555" {}',
      "export def make_and_drop :: i32 -> i32 = \\x ->",
      "    let m = IEmpty.Methods {}",
      "    let o: IEmpty = Com.object 0 m",
      "    let _ = Com.clone (ref o)",
      "    x",
    ].join("\n") + "\n",
  );
  const trapRetIr = join(root, "com-obj-trap-return.ll");
  execute(compiler, [
    "build",
    trapRetDir,
    "--no-cache",
    "-O0",
    "--emit",
    "llvm",
    "--trap-mode",
    "return",
    "-o",
    trapRetIr,
  ]);
  const trapIrText = readFileSync(trapRetIr, "utf8");
  const comDefLines = trapIrText
    .split(/\r?\n/)
    .filter((line) => line.startsWith("define ") && line.includes("@tz.com."));
  assert.ok(comDefLines.length > 0, "expected @tz.com.* definitions in --trap-mode return IR");
  for (const line of comDefLines) {
    assert.ok(!line.includes("%tz.context"), `COM vtable entry must not take %tz.context: ${line}`);
  }

  for (const opt of ["-O0", "-O3"]) {
    execute(compiler, ["test", fixture, opt, "--link", hostObj], true, {
      TSUZURI_MAXPROCS: "1",
    });
  }

  // WASM target reaching `Com.object` is rejected with `E1008` (`abi_native_only`).
  const wasmOut = join(root, "com-obj.wasm");
  const wasmRes = execute(
    compiler,
    ["build", fixture, "--no-cache", "--target", "wasm32", "--json", "-o", wasmOut],
    false,
  );
  assert.notEqual(wasmRes.status, 0);
  assert.match(wasmRes.stderr, /"code":"E1008"/);
  assert.match(wasmRes.stderr, /"kind":"abi_native_only"/);
  console.log("com objects: all E2E cases passed.");
} finally {
  rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
