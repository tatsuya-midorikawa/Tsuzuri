import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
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

const root = mkdtempSync(join(tmpdir(), "tsuzuri-com-"));
try {
  const fixture = join(repository, "tests/fixtures/com_interfaces");
  const hostSource = join(repository, "tests/com_interfaces_host.c");
  const hostObj = join(root, process.platform === "win32" ? "host.obj" : "host.o");
  execute(clang, [...hostCompileFlags(), "-O1", "-c", hostSource, "-o", hostObj]);

  // 1. `tsuzuri run` with `--link` (child exits 42 -> `E2005: program exited with code 42`).
  const runRes = execute(compiler, ["run", fixture, "--no-cache", "--link", hostObj], false, {
    TSUZURI_MAXPROCS: "1",
  });
  assert.match(runRes.stderr, /program exited with code 42/, `${runRes.stdout}\n${runRes.stderr}`);

  // 2. Native `-O0` and `-O3` executables, including `TSUZURI_MAXPROCS=1` blocking handoff and `--allocator counting`.
  const exeSuffix = process.platform === "win32" ? ".exe" : "";
  for (const opt of ["-O0", "-O3"]) {
    const exe = join(root, `com${opt}${exeSuffix}`);
    execute(compiler, ["build", fixture, "--no-cache", opt, "--link", hostObj, "-o", exe]);
    const res = execute(exe, [], false, { TSUZURI_MAXPROCS: "1" });
    assert.equal(res.status, 42, `${opt} expected exit 42:\n${res.stdout}\n${res.stderr}`);

    const countingExe = join(root, `com-counting${opt}${exeSuffix}`);
    execute(compiler, [
      "build",
      fixture,
      "--no-cache",
      opt,
      "--allocator",
      "counting",
      "--link",
      hostObj,
      "-o",
      countingExe,
    ]);
    const countRes = execute(countingExe, [], false, { TSUZURI_MAXPROCS: "1" });
    assert.equal(countRes.status, 42, `counting ${opt} expected exit 42:\n${countRes.stdout}\n${countRes.stderr}`);
    console.log(`com interfaces: native ${opt} passed`);
  }
  execute(compiler, ["test", fixture, "--link", hostObj], true, {
    TSUZURI_MAXPROCS: "1",
  });

  // 3. Reaching COM from `--target wasm32` fails with `E1008` (`abi_native_only`).
  const wasmOut = join(root, "com.wasm");
  const wasmRes = execute(
    compiler,
    ["build", fixture, "--no-cache", "--target", "wasm32", "--json", "-o", wasmOut],
    false,
  );
  assert.notEqual(wasmRes.status, 0);
  assert.match(wasmRes.stderr, /"code":"E1008"/);
  assert.match(wasmRes.stderr, /"kind":"abi_native_only"/);

  // 4. Unreached `extern interface` declarations succeed on `--target wasm32`.
  const declOnlyDir = join(root, "decl-only");
  mkdirSync(declOnlyDir, { recursive: true });
  writeFileSync(
    join(declOnlyDir, "Main.tz"),
    '@trusted\nextern interface IDeclOnly : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {\n    ping :: unit -> i32\n}\nexport def answer :: i64 = 42\n',
  );
  execute(compiler, [
    "build",
    declOnlyDir,
    "--no-cache",
    "--target",
    "wasm32",
    "-o",
    join(root, "decl-only.wasm"),
  ]);

  // 5. Non-Windows native build reaching `Com.create` reports `E2002` (`platform_unsupported_api`).
  if (process.platform !== "win32") {
    const createDir = join(root, "win-only");
    mkdirSync(createDir, { recursive: true });
    writeFileSync(
      join(createDir, "Main.tz"),
      '@trusted\nextern interface IOnlyWin : Com.IUnknown "6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011" {\n    ping :: unit -> i32\n}\ndef main :: unit -> i32 = \\() ->\n    let r: Result<IOnlyWin, i32> = Com.create "DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7" 1i32u\n    if Result.is_ok (ref r) then 0i32 else 1i32\n',
    );
    const nonWin = execute(
      compiler,
      ["build", createDir, "--no-cache", "--json", "-o", join(root, "win-only-exe")],
      false,
    );
    assert.notEqual(nonWin.status, 0);
    assert.match(nonWin.stderr, /"code":"E2002"/);
    assert.match(nonWin.stderr, /"kind":"platform_unsupported_api"/);
  }
  console.log("com interfaces: all cases passed");
} finally {
  rmSync(root, { recursive: true, force: true });
}
