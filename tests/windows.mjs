import assert from "node:assert/strict";
import { existsSync, linkSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { peExtendedCharacteristics, peHeaders, peLoadConfig, peResources, peSections, unwindFunctions, writeTestRes } from "./windows-pe.mjs";

const selfPath = fileURLToPath(import.meta.url);
const repository = resolve(dirname(selfPath), "..");
const isMain = Boolean(process.argv[1]) && resolve(process.argv[1]) === selfPath;

function currentClang() {
  return process.env.TSUZURI_CLANG ?? "clang";
}

function isBundledClang(clangBin = currentClang()) {
  return /tsuzuri-clang(?:\.exe)?$/i.test(clangBin);
}

function msvcNativeFlags() {
  const named = `${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`;
  return [`--target=${named}`, "-fuse-ld=lld", "-Wno-override-module", "-D_CRT_SECURE_NO_WARNINGS"];
}

function cCompileFlags(clangBin = currentClang()) {
  return isBundledClang(clangBin) ? ["-D_CRT_SECURE_NO_WARNINGS"] : msvcNativeFlags();
}

function execute(program, args, success = true, env = {}, input = undefined) {
  const result = spawnSync(program, args, { input, encoding: "utf8", timeout: 180000, env: { ...process.env, ...env }, maxBuffer: 8 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}

let sharedWorkDir = null;
let sharedLauncher = null;
let sharedShimObj = null;
let buildCounter = 0;

function ensureSharedWorkDir() {
  if (!sharedWorkDir) {
    sharedWorkDir = mkdtempSync(join(tmpdir(), "tsuzuri-win-gui-"));
    process.on("exit", () => {
      try { rmSync(sharedWorkDir, { recursive: true, force: true }); } catch {}
    });
  }
  return sharedWorkDir;
}

function ensureLauncher(workDir = ensureSharedWorkDir(), clangBin = currentClang()) {
  if (sharedLauncher && existsSync(sharedLauncher)) return sharedLauncher;
  const out = join(workDir, "windows_launch.exe");
  execute(clangBin, [...cCompileFlags(clangBin), "-O1", join(repository, "tests/windows_launch.c"), "-o", out]);
  sharedLauncher = out;
  return out;
}

export function launchWithoutHandles(exe, args = [], options = {}) {
  if (process.platform !== "win32") throw new Error("launchWithoutHandles requires a Windows host");
  const launcher = options.launcher ?? ensureLauncher(options.directory, options.clang);
  const launchArgs = ["--no-handles"];
  if (options.firstException) launchArgs.push("--first-exception");
  if (options.debugStrings) launchArgs.push("--debug-strings", options.debugStrings);
  if (options.timeoutMs !== undefined) launchArgs.push("--timeout-ms", String(options.timeoutMs));
  launchArgs.push("--", exe, ...args);
  const result = execute(launcher, launchArgs, true, options.env ?? {});
  const lastLine = result.stdout.trim().split(/\r?\n/).pop() ?? "";
  assert.notEqual(lastLine, "timeout", `child timed out: ${exe} ${args.join(" ")}`);
  const match = lastLine.match(/^exit=0x([0-9a-fA-F]{8})$/);
  assert.ok(match, `unexpected windows_launch output for ${exe}:\n${result.stdout}\n${result.stderr}`);
  return Number.parseInt(match[1], 16) >>> 0;
}

export function buildGui(fixture, flags = [], options = {}) {
  if (process.platform !== "win32") throw new Error("buildGui requires a Windows host");
  const workDir = options.directory ?? ensureSharedWorkDir();
  const compilerBin = options.compiler ?? resolve(process.argv[2] ?? join(repository, "target/release/tsuzuri.exe"));
  const clangBin = options.clang ?? currentClang();
  if (!sharedShimObj || !existsSync(sharedShimObj)) {
    const obj = join(workDir, "windows_gui_shim.obj");
    execute(clangBin, [...cCompileFlags(clangBin), "-c", "-O1", join(repository, "tests/windows_gui_shim.c"), "-o", obj]);
    sharedShimObj = obj;
  }
  const fixturePath = existsSync(fixture) ? fixture : join(repository, "tests/fixtures/windows_gui", fixture);
  const out = options.output ?? join(workDir, `gui-${++buildCounter}.exe`);
  execute(compilerBin, ["build", fixturePath, "--no-cache", "--link", sharedShimObj, "-l", "user32", ...flags, "-o", out], true, options.env ?? {});
  return out;
}

function runGuiStage(compiler, clang, directory) {
  sharedLauncher = null;
  sharedShimObj = null;
  const toolchainLabel = isBundledClang(clang) ? "bundled MinGW" : "LLVM MSVC";
  const cFlags = cCompileFlags(clang);
  const launcher = ensureLauncher(directory, clang);

  // 1. launch_without_handles
  const probeOut = join(directory, "gui-probe.txt");
  assert.equal(launchWithoutHandles(launcher, ["--probe", probeOut], { launcher }), 0);
  const probeLines = readFileSync(probeOut, "utf8").trim().split(/\r?\n/);
  assert.equal(probeLines.length, 3);
  for (let fd = 0; fd < 3; fd++) {
    assert.match(probeLines[fd], new RegExp(`^fd${fd}=-2 handle${fd}=(?:0+|0x0+|\\(null\\))$`, "i"));
  }

  // 2. debug_strings
  const probeDebug = join(directory, "gui-probe-debug.txt");
  assert.equal(launchWithoutHandles(launcher, ["--probe-debug"], { launcher, debugStrings: probeDebug }), 0);
  assert.deepEqual(readFileSync(probeDebug, "utf8").trimEnd().split("\n"), ["probe 1", "probe 2"]);

  // 3. launch_exit_codes
  for (const code of [0, 7, 255]) {
    const exitDir = join(directory, `gui-exit-${code}`);
    mkdirSync(exitDir, { recursive: true });
    writeFileSync(join(exitDir, "Main.tz"), `def main :: unit -> i32 = \\() -> ${code}\n`);
    const exitExe = join(directory, `gui-exit-${code}.exe`);
    execute(compiler, ["build", exitDir, "--no-cache", "-o", exitExe]);
    assert.equal(launchWithoutHandles(exitExe, [], { launcher }), code);
  }

  const allowedTrapCodes = [0xc000001d];
  const dispatchedTrapCodes = [0xc000001d];
  const kernelTrapCodes = [0xc000001d];

  for (const optimization of ["-O0", "-O3"]) {
    // 4. io_without_handles (W08: try_writeln -> Unavailable (13), try_readln -> Unavailable (24), Debug.print -> OutputDebugStringW)
    const ioExe = join(directory, `gui-io${optimization}.exe`);
    execute(compiler, ["build", join(repository, "tests/fixtures/windows_gui/io"), "--no-cache", optimization, "-o", ioExe]);
    assert.equal(execute(ioExe, [], false).status, 10, `io with handles ${optimization}`);
    assert.equal(launchWithoutHandles(ioExe, [], { launcher }), 13, `io without handles ${optimization}`);

    const ioReadExe = join(directory, `gui-io-read${optimization}.exe`);
    execute(compiler, ["build", join(repository, "tests/fixtures/windows_gui/io_read"), "--no-cache", optimization, "-o", ioReadExe]);
    assert.equal(launchWithoutHandles(ioReadExe, [], { launcher }), 24, `io_read without handles ${optimization}`);

    const debugGuiExe = join(directory, `gui-debug${optimization}.exe`);
    execute(compiler, ["build", join(repository, "tests/fixtures/windows_gui/debug_out"), "--no-cache", optimization, "-o", debugGuiExe]);
    const debugGuiOds = join(directory, `gui-debug-ods${optimization}.txt`);
    assert.equal(launchWithoutHandles(debugGuiExe, [], { launcher, debugStrings: debugGuiOds }), 5, `debug without handles ${optimization}`);
    assert.deepEqual(readFileSync(debugGuiOds, "utf8").trimEnd().split("\n"), ["note", "", "tail"]);

    const ioTrapExe = join(directory, `gui-io-trap${optimization}.exe`);
    execute(compiler, ["build", join(repository, "tests/fixtures/windows_gui/io_trap"), "--no-cache", optimization, "-o", ioTrapExe]);
    assert.equal(execute(ioTrapExe, [], false).status, 0, `io_trap with handles ${optimization}`);
    const ioTrapCode = launchWithoutHandles(ioTrapExe, [], { launcher });
    assert.ok(allowedTrapCodes.includes(ioTrapCode), `io_trap without handles ${optimization}: 0x${ioTrapCode.toString(16)}`);

    // W32: top-level expression display fails with status 1 without handles; --overflow-report falls back to OutputDebugStringW.
    const topGuiDir = join(directory, `gui-top${optimization}`);
    mkdirSync(topGuiDir, { recursive: true });
    writeFileSync(join(topGuiDir, "Main.tz"), "42\n");
    const topGuiExe = join(directory, `gui-top${optimization}.exe`);
    execute(compiler, ["build", topGuiDir, "--no-cache", optimization, "-o", topGuiExe]);
    const topWithHandles = execute(topGuiExe, [], false);
    assert.equal(topWithHandles.status, 0, `top with handles status ${optimization}`);
    assert.equal(topWithHandles.stdout, "42\n", `top with handles stdout ${optimization}`);
    assert.equal(launchWithoutHandles(topGuiExe, [], { launcher }), 1, `top without handles ${optimization}`);

    const ovfGuiDir = join(directory, `gui-ovf${optimization}`);
    mkdirSync(ovfGuiDir, { recursive: true });
    writeFileSync(
      join(ovfGuiDir, "Main.tz"),
      "def grow :: i32u -> i32u = \\x -> x * 3i32u\ndef main :: unit -> i32 = \\() -> if grow 4000000000i32u == 3410065408i32u then 0 else 1\n",
    );
    const ovfGuiExe = join(directory, `gui-ovf${optimization}.exe`);
    execute(compiler, ["build", ovfGuiDir, "--no-cache", "--overflow-report", optimization, "-o", ovfGuiExe]);
    const ovfOds = join(directory, `gui-ovf-ods${optimization}.txt`);
    assert.equal(launchWithoutHandles(ovfGuiExe, [], { launcher, debugStrings: ovfOds }), 0, `ovf without handles + debugStrings ${optimization}`);
    const ovfOdsLines = readFileSync(ovfOds, "utf8").trimEnd().split("\n");
    assert.equal(ovfOdsLines.length, 1, `ovf debugStrings lines ${optimization}: ${JSON.stringify(ovfOdsLines)}`);
    assert.ok(ovfOdsLines[0].startsWith("warning: integer overflow wrapped at "), `ovf debugStrings text ${optimization}: ${ovfOdsLines[0]}`);
    assert.equal(launchWithoutHandles(ovfGuiExe, [], { launcher }), 0, `ovf without handles no debugger ${optimization}`);
    const ovfPipeOds = join(directory, `gui-ovf-pipe-ods${optimization}.txt`);
    const ovfWithHandles = execute(launcher, ["--debug-strings", ovfPipeOds, "--", ovfGuiExe]);
    assert.match(ovfWithHandles.stdout.trim(), /^exit=0x00000000$/);
    assert.ok(ovfWithHandles.stderr.trim().startsWith("warning: integer overflow wrapped at "), `ovf with handles stderr ${optimization}: ${ovfWithHandles.stderr}`);
    assert.equal(readFileSync(ovfPipeOds, "utf8"), "", `ovf with handles should not write debugStrings ${optimization}`);

    // 5. message_window
    const pumpExe = buildGui("pump", [optimization], { compiler, clang, directory });
    assert.equal(execute(pumpExe, [], false).status, 3, `pump with handles ${optimization}`);
    assert.equal(launchWithoutHandles(pumpExe, [], { launcher }), 3, `pump without handles ${optimization}`);

    // 6. message_window_reentry
    const reentryExe = buildGui("reentry", [optimization], { compiler, clang, directory });
    assert.equal(execute(reentryExe, [], false).status, 2, `reentry with handles ${optimization}`);
    assert.equal(launchWithoutHandles(reentryExe, [], { launcher }), 2, `reentry without handles ${optimization}`);

    // 7. tzroutine_wakes_pump
    const wakeExe = buildGui("wake", [optimization], { compiler, clang, directory });
    for (const procs of ["1", "4"]) {
      const env = { TSUZURI_MAXPROCS: procs };
      assert.equal(execute(wakeExe, [], false, env).status, 1, `wake with handles ${optimization} P=${procs}`);
      assert.equal(launchWithoutHandles(wakeExe, [], { launcher, env }), 1, `wake without handles ${optimization} P=${procs}`);
    }

    // 8. trap_in_dispatched_callback
    const trapTimerExe = buildGui("trap_timer", [optimization], { compiler, clang, directory });
    const timerMarker = join(directory, `marker-timer${optimization}.txt`);
    const timerCode = launchWithoutHandles(trapTimerExe, [timerMarker], { launcher });
    assert.ok(dispatchedTrapCodes.includes(timerCode), `trap_timer ${optimization}: 0x${timerCode.toString(16)}`);
    assert.ok(!existsSync(timerMarker), `trap_timer marker should not exist (${optimization})`);

    // 9. trap_in_kernel_callback
    const trapCreateExe = buildGui("trap_create", [optimization], { compiler, clang, directory });
    const createMarker = join(directory, `marker-create${optimization}.txt`);
    const createCode = launchWithoutHandles(trapCreateExe, [createMarker], { launcher });
    assert.ok(kernelTrapCodes.includes(createCode), `trap_create ${optimization}: 0x${createCode.toString(16)}`);
    assert.ok(!existsSync(createMarker), `trap_create marker should not exist (${optimization})`);

    // W07: SetTimer TIMERPROC callback trap in a Tsuzuri executable is caught by VEH and terminates with 0xC000001D.
    const trapTimerProcExe = buildGui("trap_timer_proc", [optimization], { compiler, clang, directory });
    const timerProcMarker = join(directory, `marker-timerproc${optimization}.txt`);
    assert.equal(launchWithoutHandles(trapTimerProcExe, [timerProcMarker], { launcher }), 0xc000001d, `trap_timer_proc ${optimization}`);
    assert.ok(!existsSync(timerProcMarker), `trap_timer_proc marker should not exist (${optimization})`);

    // W12: RegisterClassExW static WNDPROC (WM_CREATE, SendMessageW, PostMessageW, WM_CLOSE -> DestroyWindow -> WM_DESTROY reentry),
    // SetTimer TIMERPROC, TrySubmitThreadpoolCallback boundary wait, outside pseudo-G deadlock, and post-main callback trap.
    const w12WndExe = buildGui("w12_wndclass", [optimization], { compiler, clang, directory });
    assert.equal(launchWithoutHandles(w12WndExe, [], { launcher }), 42, `w12_wndclass ${optimization}`);

    const w12DeadExe = buildGui("w12_deadlock", [optimization], { compiler, clang, directory });
    const w12DeadOds = join(directory, `w12-dead${optimization}.txt`);
    assert.equal(launchWithoutHandles(w12DeadExe, [], { launcher, debugStrings: w12DeadOds }), 0xc000001d, `w12_deadlock ${optimization}`);
    assert.match(readFileSync(w12DeadOds, "utf8"), /all tzroutines are asleep - deadlock!/);

    const w12AfterExe = buildGui("w12_after_main", [optimization], { compiler, clang, directory });
    const w12AfterOds = join(directory, `w12-after${optimization}.txt`);
    assert.equal(launchWithoutHandles(w12AfterExe, [], { launcher, debugStrings: w12AfterOds }), 0xc000001d, `w12_after_main ${optimization}`);
    assert.match(readFileSync(w12AfterOds, "utf8"), /a callback was called after main returned/);

    // W22: FnPtr<F> stored in a record and passed through a partially applied extern to RegisterClassExW.
    const w22FnPtrExe = buildGui("w22_fnptr", [optimization], { compiler, clang, directory });
    assert.equal(launchWithoutHandles(w22FnPtrExe, [], { launcher }), 42, `w22_fnptr ${optimization}`);

    // W23: Anchor<AppState> in GWLP_USERDATA: WNDPROC updates state, self-SendMessageW hits Busy, and RAII Drop DestroyWindow hits Stale.
    const w23AnchorExe = buildGui("w23_anchor", [optimization], { compiler, clang, directory });
    assert.equal(launchWithoutHandles(w23AnchorExe, [], { launcher }), 42, `w23_anchor ${optimization}`);

    // W13: GetClientRect (ref mut Rect), SetWindowTextW / GetWindowTextW (@count + ref mut [i16u..]), and PeekMessageW (ref mut Msg).
    const w13Win32Exe = buildGui("w13_win32", [optimization], { compiler, clang, directory });
    assert.equal(launchWithoutHandles(w13Win32Exe, [], { launcher }), 42, `w13_win32 ${optimization}`);

    // W20: ZString.literal, ZString.of, Maybe<ref ZString>, lstrlenW, SetWindowTextW, and GetWindowTextW round-trip.
    const w20ZStringExe = buildGui("w20_zstring", [optimization], { compiler, clang, directory });
    assert.equal(launchWithoutHandles(w20ZStringExe, [], { launcher }), 42, `w20_zstring ${optimization}`);

    // W28: Win32 UI scenarios (p, a..f) on `main` vs `Routine.with_locked_thread` fibers, each in a fresh process.
    const uiFiberObj = join(directory, `windows_ui_fiber${optimization}.obj`);
    execute(clang, [...cFlags, "-Wall", "-Wextra", "-Werror", "-c", optimization, join(repository, "tests/windows_ui_fiber.c"), "-o", uiFiberObj]);
    const w28Exe = buildGui("ui_fiber", [optimization, "--link", uiFiberObj, "-l", "ole32", "-l", "shell32", "-l", "uuid"], { compiler, clang, directory });
    for (const which of ["p", "a", "b", "c", "d", "e", "f"]) {
      for (const mode of ["main", "locked"]) {
        const res = spawnSync(w28Exe, [mode, which], { encoding: "utf8", timeout: 60000 });
        assert.ifError(res.error);
        assert.equal(res.status, 0, `W28 ${which} ${mode} ${optimization} (${toolchainLabel}): status=${res.status}\nstdout=${res.stdout}\nstderr=${res.stderr}`);
        const committedBytes = Number(res.stdout.trim());
        assert.ok(Number.isFinite(committedBytes) && committedBytes > 0, `W28 ${which} ${mode} ${optimization}: invalid bytes '${res.stdout}'`);
        console.log(`W28 ${which} ${mode} ${optimization} (${toolchainLabel}): ${(committedBytes / 1024).toFixed(1)} KiB`);
      }
    }

    // W28 + W07: a locked fiber (`Routine.with_locked_thread`) that overflows its stack reports `trap: stack overflow` via VEH (`0xC00000FD`).
    const lockedOverflowDir = join(directory, `w28-locked-overflow${optimization}`);
    mkdirSync(lockedOverflowDir, { recursive: true });
    writeFileSync(join(lockedOverflowDir, "Main.tz"), [
      "@trusted",
      'extern "GetCurrentProcessId" def current_pid :: unit -> i32u',
      "",
      "def rec burn :: i64 -> i64",
      "fn rec burn depth =",
      "    if depth <= 0 then (current_pid ()) as i64",
      "    else",
      "        let before = (current_pid ()) as i64",
      "        let inner = burn (depth - 1)",
      "        let after = (current_pid ()) as i64",
      "        (before ^ inner) + after",
      "",
      "def main :: unit -> i32 = \\() ->",
      "    let ch: Channel<i64> = Channel.make 1",
      "    let out = Channel.share ch",
      "    tzroutine {",
      "        let v = Routine.with_locked_thread (\\() -> burn 200000)",
      "        Channel.send out v",
      "    }",
      "    match Channel.recv ch with",
      "    | Maybe.Some v -> v as i32",
      "    | Maybe.None -> 0i32",
      "",
    ].join("\n"));
    const lockedOverflowExe = join(directory, `w28-locked-overflow${optimization}.exe`);
    execute(compiler, ["build", lockedOverflowDir, "--no-cache", optimization, "-o", lockedOverflowExe]);
    const lockedOds = join(directory, `w28-locked-ods${optimization}.txt`);
    assert.equal(launchWithoutHandles(lockedOverflowExe, [], { launcher, debugStrings: lockedOds, timeoutMs: 30000 }), 0xc00000fd,
      `W28 locked fiber overflow exit code ${optimization}`);
    assert.match(readFileSync(lockedOds, "utf8"), /trap: stack overflow/, `W28 locked fiber overflow report ${optimization}`);

    // W07: C host linking `--emit object` (no VEH) terminates with 0xC000001D in both TIMERPROC and WM_CREATE.
    const tickDir = join(directory, `tick-obj${optimization}`);
    mkdirSync(tickDir, { recursive: true });
    writeFileSync(join(tickDir, "Main.tz"), "export def on_tick :: i64 -> i64\nfn on_tick divisor = 10 / divisor\n");
    for (const trapInfo of [false, true]) {
      const tag = `${optimization}${trapInfo ? "-info" : ""}`;
      const tickObj = join(directory, `tick${tag}.obj`);
      execute(compiler, ["build", tickDir, "--no-cache", optimization, ...(trapInfo ? ["--trap-info"] : []), "--emit", "object", "-o", tickObj]);
      const hostExe = join(directory, `trap-host${tag}.exe`);
      execute(clang, [...cFlags, optimization, join(repository, "tests/windows_trap_host.c"), tickObj, "-luser32", "-o", hostExe]);
      if (trapInfo) {
        const ods = join(directory, `ods-host${tag}.txt`);
        assert.equal(launchWithoutHandles(hostExe, ["timer"], { launcher, debugStrings: ods }), 0xc000001d);
        assert.match(readFileSync(ods, "utf8"), /trap: integer division by zero/);
      } else {
        assert.equal(launchWithoutHandles(hostExe, ["timer"], { launcher }), 0xc000001d);
      }
      assert.equal(launchWithoutHandles(hostExe, ["create"], { launcher }), 0xc000001d);
    }
  }

  // 10. pe_headers & W09 (--subsystem windows / [windows] subsystem)
  const consoleCheckExe = join(directory, "pe-console.exe");
  const peConsoleDir = join(directory, "pe-console");
  mkdirSync(peConsoleDir, { recursive: true });
  writeFileSync(join(peConsoleDir, "Main.tz"), "def main :: unit -> i32 = \\() -> 7\n");
  execute(compiler, ["build", peConsoleDir, "--no-cache", "-o", consoleCheckExe]);
  const consolePe = peHeaders(consoleCheckExe);
  assert.equal(consolePe.subsystem, 3);
  assert.equal(consolePe.machine, process.arch);

  const explicitConsoleExe = join(directory, "pe-explicit-console.exe");
  execute(compiler, ["build", peConsoleDir, "--no-cache", "--subsystem", "console", "-o", explicitConsoleExe]);
  assert.equal(peHeaders(explicitConsoleExe).subsystem, 3);

  const cliGuiExe = join(directory, "pe-cli-gui.exe");
  execute(compiler, ["build", peConsoleDir, "--no-cache", "--subsystem", "windows", "-o", cliGuiExe]);
  const cliGuiPe = peHeaders(cliGuiExe);
  assert.equal(cliGuiPe.subsystem, 2);
  assert.equal(cliGuiPe.machine, process.arch);
  assert.equal(launchWithoutHandles(cliGuiExe, [], { launcher }), 7);
  assert.equal(execute(cliGuiExe, [], false).status, 7);

  // Manifest `[windows] subsystem = "windows"`, CLI override `--subsystem console`, `run`, `test`, and build cache.
  const manifestGuiDir = join(directory, "manifest-gui");
  mkdirSync(manifestGuiDir, { recursive: true });
  writeFileSync(join(manifestGuiDir, "Tsuzuri.toml"), '[package]\nname = "gui-app"\nversion = "0.1.0"\n\n[windows]\nsubsystem = "windows"\n');
  writeFileSync(join(manifestGuiDir, "Main.tz"), 'def main :: unit -> i32 = \\() ->\n    let! res = IO.try_puts "hi"\n    match res with\n    | Result.Ok () -> 0\n    | Result.Error IO.Unavailable -> 13\n    | Result.Error _ -> 11\n\ntest "runner stays console" = assert (1 + 1 == 2)\n');
  const subsysCacheDir = join(directory, "subsys-cache");
  mkdirSync(subsysCacheDir, { recursive: true });
  const cacheEnv = { TSUZURI_CACHE_DIR: subsysCacheDir };
  const manifestGuiExe = join(directory, "manifest-gui.exe");
  execute(compiler, ["build", manifestGuiDir, "-o", manifestGuiExe], true, cacheEnv);
  assert.equal(peHeaders(manifestGuiExe).subsystem, 2);
  assert.equal(launchWithoutHandles(manifestGuiExe, [], { launcher }), 13);
  execute(compiler, ["build", manifestGuiDir, "-o", manifestGuiExe], true, cacheEnv);
  const countCacheEntries = () => readdirSync(subsysCacheDir).filter((name) => /^[0-9a-f]{64}$/.test(name)).length;
  assert.equal(countCacheEntries(), 1);
  const overrideConsoleExe = join(directory, "manifest-override.exe");
  execute(compiler, ["build", manifestGuiDir, "--subsystem", "console", "-o", overrideConsoleExe], true, cacheEnv);
  assert.equal(peHeaders(overrideConsoleExe).subsystem, 3);
  assert.equal(countCacheEntries(), 2);
  assert.equal(execute(compiler, ["run", manifestGuiDir, "--subsystem", "windows"]).stdout, "hi\n");
  execute(compiler, ["test", manifestGuiDir]);

  const guiProbeC = join(directory, "pe_gui_probe.c");
  writeFileSync(guiProbeC, "int main(void) { return 0; }\n");
  const guiProbeExe = join(directory, "pe-gui.exe");
  const guiSubsysFlags = isBundledClang(clang)
    ? ["-Wl,--subsystem,windows"]
    : ["-Xlinker", "/subsystem:windows", "-Xlinker", "/entry:mainCRTStartup"];
  execute(clang, [...cFlags, ...guiSubsysFlags, guiProbeC, "-o", guiProbeExe]);
  const guiPe = peHeaders(guiProbeExe);
  assert.equal(guiPe.subsystem, 2);
  assert.equal(guiPe.machine, process.arch);

  // 11. pe_resources
  const resFile = join(directory, "test.res");
  writeTestRes(resFile, [
    { type: 24, name: 1, language: 1033, data: "<assembly xmlns=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\"/>" },
    { type: 16, name: 1, language: 1033, data: "version-payload" },
  ]);
  const resExe = join(directory, "pe-res.exe");
  execute(clang, [...cFlags, guiProbeC, resFile, "-o", resExe]);
  const resources = peResources(resExe);
  assert.ok(resources.some((r) => r.type === 24 && r.name === 1 && r.language === 1033), JSON.stringify(resources));
  assert.ok(resources.some((r) => r.type === 16 && r.name === 1 && r.language === 1033), JSON.stringify(resources));
  assert.deepEqual(peResources(manifestGuiExe), [], "executable without [windows] resource keys must have no .rsrc");

  // 11b. W10: [windows] manifest, icon, version, resources (.rc / .res), icon renumbering, cache, and diagnostics.
  const winResFixtures = join(repository, "tests/fixtures/windows_resources");
  const w10AppDir = join(directory, "w10-app");
  mkdirSync(w10AppDir, { recursive: true });
  writeFileSync(join(w10AppDir, "app.manifest"), readFileSync(join(winResFixtures, "app.manifest")));
  const baseIcoBytes = Buffer.from(readFileSync(join(winResFixtures, "app.ico")));
  writeFileSync(join(w10AppDir, "app.ico"), baseIcoBytes);
  writeFileSync(
    join(w10AppDir, "Tsuzuri.toml"),
    '[package]\nname = "w10-app"\nversion = "0.1.0"\n\n[windows]\nsubsystem = "windows"\nmanifest = "app.manifest"\nicon = "app.ico"\nversion = "1.2.3.4"\n',
  );
  writeFileSync(
    join(w10AppDir, "Main.tz"),
    '@trusted\nextern "GetACP" def get_acp :: unit -> i32u\nexport def check_wasm :: i32 = 42i32\ndef main :: unit -> i32 = \\() -> (get_acp ()) as i32\n\ntest "runner ignores windows resources" = assert (1 + 1 == 2)\n',
  );
  const w10CacheDir = join(directory, "w10-cache");
  mkdirSync(w10CacheDir, { recursive: true });
  const w10CacheEnv = { TSUZURI_CACHE_DIR: w10CacheDir, TSUZURI_RC: "" };
  const countW10Cache = () => readdirSync(w10CacheDir).filter((name) => /^[0-9a-f]{64}$/.test(name)).length;
  for (const optimization of ["-O0", "-O3"]) {
    const w10Exe = join(directory, `w10-app${optimization}.exe`);
    // Even with TSUZURI_RC="" (no resource compiler), pure-Rust manifest + icon + version succeed and hit cache.
    execute(compiler, ["build", w10AppDir, optimization, "-o", w10Exe], true, w10CacheEnv);
    const entries = peResources(w10Exe);
    assert.equal(entries.filter((r) => r.type === 24).length, 1, `expected single RT_MANIFEST: ${JSON.stringify(entries)}`);
    assert.ok(entries.some((r) => r.type === 24 && r.name === 1 && r.language === 1033));
    assert.ok(entries.some((r) => r.type === 3 && r.name === 1 && r.language === 1033));
    assert.ok(entries.some((r) => r.type === 3 && r.name === 2 && r.language === 1033));
    assert.ok(entries.some((r) => r.type === 14 && r.name === 1 && r.language === 1033));
    assert.ok(entries.some((r) => r.type === 16 && r.name === 1 && r.language === 1033));
    assert.equal(launchWithoutHandles(w10Exe, [], { launcher }), 65001, `GetACP UTF-8 manifest ${optimization}`);
  }
  assert.equal(countW10Cache(), 2);
  execute(compiler, ["build", w10AppDir, "-O0", "-o", join(directory, "w10-app-hit.exe")], true, w10CacheEnv);
  assert.equal(countW10Cache(), 2, "second identical W10 build must hit BuildCache");
  const tweakedIco = Buffer.from(baseIcoBytes);
  tweakedIco[tweakedIco.length - 1] ^= 0xff;
  writeFileSync(join(w10AppDir, "app.ico"), tweakedIco);
  execute(compiler, ["build", w10AppDir, "-O0", "-o", join(directory, "w10-app-miss.exe")], true, w10CacheEnv);
  assert.equal(countW10Cache(), 3, "1-byte change in app.ico must invalidate BuildCache");
  writeFileSync(join(w10AppDir, "app.ico"), baseIcoBytes);

  // Output overwrite protection (E2003) on resource input.
  const overwriteRes = execute(compiler, ["build", w10AppDir, "--no-cache", "--json", "-o", join(w10AppDir, "app.ico")], false);
  assert.equal(JSON.parse(overwriteRes.stderr.trim().split("\n").filter((l) => l.startsWith("{")).pop()).code, "E2003");

  // `tsuzuri test` and `--target wasm32` ignore `[windows]` resource keys.
  execute(compiler, ["test", w10AppDir]);
  execute(compiler, ["build", w10AppDir, "--no-cache", "--target", "wasm32", "-o", join(directory, "w10-app.wasm")]);

  // `.rc` compilation + icon renumbering (`icon` + `dialog.rc`) and duplicate detection (`version` + `version.rc`).
  const w10RcDir = join(directory, "w10-rc");
  mkdirSync(w10RcDir, { recursive: true });
  writeFileSync(join(w10RcDir, "app.ico"), baseIcoBytes);
  writeFileSync(join(w10RcDir, "dialog.rc"), readFileSync(join(winResFixtures, "dialog.rc")));
  writeFileSync(join(w10RcDir, "version.rc"), readFileSync(join(winResFixtures, "version.rc")));
  writeFileSync(join(w10RcDir, "Main.tz"), "def main :: unit -> i32 = \\() -> 0\n");
  writeFileSync(
    join(w10RcDir, "Tsuzuri.toml"),
    '[package]\nname = "w10-rc"\nversion = "0.1.0"\n\n[windows]\nicon = "app.ico"\nresources = ["dialog.rc"]\n',
  );
  const parseLastDiag = (res) => JSON.parse(res.stderr.trim().split("\n").filter((l) => l.startsWith("{")).pop());
  const missingRc = execute(compiler, ["build", w10RcDir, "--no-cache", "--json", "-o", join(directory, "w10-no-rc.exe")], false, { TSUZURI_RC: "" });
  const missingDiag = parseLastDiag(missingRc);
  assert.equal(missingDiag.code, "E2002");
  assert.equal(missingDiag.kind, "resource_compiler_missing");

  const bundledWithoutZig = isBundledClang(clang) && !existsSync(join(dirname(clang), "..", "zig", "zig.exe"));
  const rcBuildEnv = {};
  if (bundledWithoutZig) {
    const armNoRc = execute(compiler, ["build", w10RcDir, "--no-cache", "--json", "-o", join(directory, "w10-arm-no-rc.exe")], false, { PATH: "" });
    const armDiag = parseLastDiag(armNoRc);
    assert.equal(armDiag.code, "E2002");
    assert.equal(armDiag.kind, "resource_compiler_missing");
    if (process.env.LLVM_PREFIX && existsSync(join(process.env.LLVM_PREFIX, "bin", "llvm-rc.exe"))) {
      rcBuildEnv.TSUZURI_RC = join(process.env.LLVM_PREFIX, "bin", "llvm-rc.exe");
    }
  }
  if (!bundledWithoutZig || rcBuildEnv.TSUZURI_RC) {
    for (const optimization of ["-O0", "-O3"]) {
      const rcExe = join(directory, `w10-rc${optimization}.exe`);
      execute(compiler, ["build", w10RcDir, "--no-cache", optimization, "-o", rcExe], true, rcBuildEnv);
      const rcEntries = peResources(rcExe);
      for (const iconId of [1, 2, 3, 4]) {
        assert.ok(rcEntries.some((r) => r.type === 3 && r.name === iconId && r.language === 1033), `missing RT_ICON ${iconId}: ${JSON.stringify(rcEntries)}`);
      }
      assert.ok(rcEntries.some((r) => r.type === 14 && r.name === 1 && r.language === 1033));
      assert.ok(rcEntries.some((r) => r.type === 14 && r.name === 2 && r.language === 1033));
      assert.ok(rcEntries.some((r) => r.type === 5 && r.name === 100 && r.language === 1033));
    }

    writeFileSync(
      join(w10RcDir, "Tsuzuri.toml"),
      '[package]\nname = "w10-rc"\nversion = "0.1.0"\n\n[windows]\nversion = "1.2.3.4"\nresources = ["version.rc"]\n',
    );
    const conflictRes = execute(compiler, ["build", w10RcDir, "--no-cache", "--json", "-o", join(directory, "w10-conflict.exe")], false, rcBuildEnv);
    const conflictDiag = parseLastDiag(conflictRes);
    assert.equal(conflictDiag.code, "E2000");
    assert.equal(conflictDiag.kind, "windows_resource_conflict");
  }

  // 12. unwind_functions
  const unwindC = join(directory, "unwind_probe.c");
  writeFileSync(unwindC, "extern int tz_ext_callee(int);\nint tz_probe_nonleaf(int x) { return tz_ext_callee(x) + 1; }\n");
  const unwindCObj = join(directory, "unwind_probe.obj");
  execute(clang, [...cFlags, "-c", "-O1", unwindC, "-o", unwindCObj]);
  const cUnwind = unwindFunctions(unwindCObj);
  assert.ok(cUnwind.has("tz_probe_nonleaf"), `expected tz_probe_nonleaf in ${[...cUnwind].join(", ")}`);

  const unwindTzDir = join(directory, "unwind-tz");
  mkdirSync(unwindTzDir, { recursive: true });
  writeFileSync(join(unwindTzDir, "Main.tz"), "export def rec fib :: i64 -> i64\nfn rec fib n = if n <= 1 then n else fib (n - 1) + fib (n - 2)\n");
  const unwindTzObj = join(directory, "unwind_tz.obj");
  execute(compiler, ["build", unwindTzDir, "--no-cache", "-O3", "--emit", "object", "-o", unwindTzObj]);
  const tzUnwind = unwindFunctions(unwindTzObj);
  assert.ok(tzUnwind.has("tz.fn.Main.fib") && tzUnwind.has("tz.trap.fail"), `expected Tsuzuri unwind entries in ${[...tzUnwind].join(", ")}`);

  // W07: stack overflow without standard handles sends `trap: stack overflow` to OutputDebugStringW and exits 0xC00000FD.
  const deepDir = join(directory, "deep-overflow");
  mkdirSync(deepDir, { recursive: true });
  writeFileSync(join(deepDir, "Main.tz"), "def rec depth :: i64 -> i64\nfn rec depth n = if n == 0 then 0 else depth (n - 1) * 3 + n\ndef main :: unit -> i32 = \\() -> (depth 100000000) as i32\n");
  const deepExe = join(directory, "deep-overflow.exe");
  execute(compiler, ["build", deepDir, "--no-cache", "-O0", "-o", deepExe]);
  const deepOds = join(directory, "deep-ods.txt");
  assert.equal(launchWithoutHandles(deepExe, [], { launcher, debugStrings: deepOds }), 0xc00000fd);
  assert.deepEqual(readFileSync(deepOds, "utf8").trimEnd().split("\n"), ["trap: stack overflow"]);

  // W07: VEH ignores non-ud2 illegal instructions (such as ud1 on x86_64) caught by C SEH `__try`/`__except`.
  if (!isBundledClang(clang) && process.arch === "x64") {
    const ud1Dir = join(directory, "ud1-seh");
    mkdirSync(ud1Dir, { recursive: true });
    const ud1C = join(directory, "ud1_seh.c");
    writeFileSync(ud1C, [
      "#include <windows.h>",
      "#include <stdint.h>",
      "__attribute__((noinline)) static void raise_ud1(void) {",
      "  __asm__ volatile(\"ud1 %%eax, %%eax\" : : : \"eax\");",
      "}",
      "int64_t w07_catch_ud1(void) {",
      "  __try {",
      "    raise_ud1();",
      "    return -1;",
      "  } __except (GetExceptionCode() == EXCEPTION_ILLEGAL_INSTRUCTION ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) {",
      "    return 42;",
      "  }",
      "}",
      "",
    ].join("\n"));
    const ud1Obj = join(directory, "ud1_seh.obj");
    execute(clang, [...cFlags, "-c", "-O1", ud1C, "-o", ud1Obj]);
    writeFileSync(join(ud1Dir, "Main.tz"), "@trusted\nextern \"w07_catch_ud1\" def catch_ud1 :: unit -> i64\ndef main :: unit -> i32 = \\() -> (catch_ud1 ()) as i32\n");
    const ud1Exe = join(directory, "ud1-seh.exe");
    execute(compiler, ["build", ud1Dir, "--no-cache", "--link", ud1Obj, "-o", ud1Exe]);
    assert.equal(launchWithoutHandles(ud1Exe, [], { launcher }), 42);
  }

  console.log(`Windows GUI: Tsuzuri object unwind entries (${toolchainLabel}): ${tzUnwind.size}`);

  // W19: Win32 GDI `extern type local Hdc` (`GetDC` / `GetDeviceCaps` / `ReleaseDC`) stays confined
  // to the pinned OS thread across yields on 32 concurrent tzroutines with `TSUZURI_MAXPROCS=4`.
  const w19Dir = join(directory, "w19-thread-bound");
  mkdirSync(w19Dir, { recursive: true });
  writeFileSync(join(w19Dir, "Main.tz"), [
    "extern type copy Hwnd",
    "extern type local Hdc",
    "@trusted",
    'extern "GetDesktopWindow" def desktop :: unit -> Hwnd',
    "@trusted",
    'extern "GetDC" def get_dc :: Hwnd -> Maybe<Hdc>',
    "@trusted",
    'extern "GetDeviceCaps" def device_caps :: ref Hdc -> i32 -> i32',
    "@trusted",
    'extern "ReleaseDC" def release_dc :: Hwnd -> own Hdc -> i32',
    "@trusted",
    'extern "GetCurrentThreadId" def current_tid :: unit -> i32u',
    "",
    "def probe_dc :: Hwnd -> i64 = \\hwnd ->",
    "    let tid0 = current_tid ()",
    "    match get_dc hwnd with",
    "    | Maybe.None -> -10",
    "    | Maybe.Some dc ->",
    "        let mut same_tid = true",
    "        for _step = 1 to 8 do",
    "            Routine.yield ()",
    "            if current_tid () != tid0 then same_tid = false else ()",
    "        let bpp = device_caps (ref dc) 12i32",
    "        let rel = release_dc hwnd dc",
    "        if same_tid && bpp >= 0i32 && rel == 1i32 then 1 else -1",
    "",
    "def main :: unit -> i32 = \\() ->",
    "    let hwnd = desktop ()",
    "    let ch: Channel<i64> = Channel.make 32",
    "    for _w = 1 to 32 do",
    "        let out = Channel.share (ref ch)",
    "        tzroutine {",
    "            let ok = Routine.with_locked_thread (\\() -> probe_dc hwnd)",
    "            Channel.send (ref out) ok",
    "        }",
    "    let mut sum = 0",
    "    for _w = 1 to 32 do",
    "        let v = match Channel.recv (ref ch) with | Maybe.Some x -> x | Maybe.None -> 0",
    "        sum = sum + v",
    "    if sum == 32 then 42i32 else 91i32",
    "",
  ].join("\n"));
  for (const optimization of ["-O0", "-O3"]) {
    const w19Exe = join(directory, `w19-thread-bound${optimization}.exe`);
    execute(compiler, ["build", w19Dir, "--no-cache", optimization, "--subsystem", "windows", "-l", "user32", "-l", "gdi32", "-o", w19Exe]);
    for (const procs of ["1", "4"]) {
      const res = execute(launcher, ["--no-handles", "--", w19Exe], true, { TSUZURI_MAXPROCS: procs });
      assert.match(res.stdout.trim().split(/\r?\n/).pop(), /^exit=0x0000002A$/i, `w19 ${optimization} P=${procs}: ${res.stdout}`);
    }
  }
  console.log("Windows GUI: W19 extern type local Hdc (GetDC / GetDeviceCaps / ReleaseDC) passed across P=1 and P=4");

  // W16: `@last_error` captures Win32 GetLastError() and clears stale SetLastError(123) before calls (direct and tzroutine).
  const w16Dir = join(directory, "w16-last-error");
  mkdirSync(w16Dir, { recursive: true });
  writeFileSync(join(w16Dir, "Main.tz"), [
    "@trusted @last_error",
    'extern "CloseHandle" def close_raw :: i64 -> bool * i32u',
    "@trusted @last_error",
    'extern "GetCurrentProcessId" def current_pid :: unit -> i32u * i32u',
    "@trusted",
    'extern "SetLastError" def set_last_error :: i32u -> unit',
    "def probe_once :: unit -> i32u = \\() ->",
    "    let (ok, err_bad) = close_raw 0",
    "    set_last_error 123i32u",
    "    let (pid, err_cleared) = current_pid ()",
    "    if !ok && pid > 0i32u && err_cleared == 0i32u then err_bad else 99i32u",
    "def main :: unit -> i32 = \\() ->",
    "    let direct = probe_once ()",
    "    let ch: Channel<i64> = Channel.make 1",
    "    let out = Channel.share (ref ch)",
    "    tzroutine { Channel.send (ref out) (probe_once () as i64) }",
    "    let spawned = (match Channel.recv (ref ch) with | Maybe.Some x -> x | Maybe.None -> 0) as i32u",
    "    if direct == 6i32u && spawned == 6i32u then 6i32 else 91i32",
    "",
  ].join("\n"));
  execute(compiler, ["check", w16Dir]);
  for (const wasmTarget of ["wasm32", "wasm64"]) {
    const wasmRes = execute(compiler, ["build", w16Dir, "--no-cache", "--target", wasmTarget, "-o", join(directory, `w16-${wasmTarget}.wasm`)], false);
    assert.notEqual(wasmRes.status, 0);
    assert.match(wasmRes.stderr, /error\[E1008\]/, `W16 ${wasmTarget} must fail with E1008:\n${wasmRes.stderr}`);
  }
  for (const optimization of ["-O0", "-O3"]) {
    const w16Exe = join(directory, `w16-last-error${optimization}.exe`);
    execute(compiler, ["build", w16Dir, "--no-cache", optimization, "-o", w16Exe]);
    for (const procs of ["1", "4"]) {
      assert.equal(execute(w16Exe, [], false, { TSUZURI_MAXPROCS: procs }).status, 6, `W16 ${toolchainLabel} ${optimization} P=${procs}`);
    }
  }
  console.log(`Windows (${toolchainLabel}): W16 @last_error (CloseHandle=6, SetLastError(0) clear, tzroutines, WASM E1008) passed`);

  runComStage(compiler, clang, directory);

  runHardeningStage(compiler, clang, directory);

  runUcrtArgumentsDifferential(compiler, clang, directory);

  console.log(`Windows GUI: launcher, message-only windows, callbacks, tzroutine wake and PE checks passed with ${toolchainLabel}`);
}

export function runComStage(compiler, clang, directory) {
  const toolchainLabel = isBundledClang(clang) ? "bundled MinGW" : "LLVM MSVC";
  const cFlags = isBundledClang(clang) ? [] : msvcNativeFlags();
  const shimObj = join(directory, "w25_gui_shim.obj");
  execute(clang, [...cFlags, "-c", "-O1", join(repository, "tests/windows_gui_shim.c"), "-o", shimObj]);
  const rawProbeFolder = join(directory, "w25-shell-folder");
  mkdirSync(rawProbeFolder, { recursive: true });
  const probeFolder = realpathSync.native(rawProbeFolder);
  const w25Dir = join(directory, "w25-com");
  mkdirSync(w25Dir, { recursive: true });
  writeFileSync(
    join(w25Dir, "Main.tz"),
    [
      "extern type copy Hwnd",
      "",
      "@c_layout",
      "record Guid { data1: i32u, data2: i16u, data3: i16u, data4: [ubyte; 8] }",
      "@c_layout",
      "record D2D1ColorF { r: f32, g: f32, b: f32, a: f32 }",
      "@c_layout",
      "record D2D1Point2F { x: f32, y: f32 }",
      "@c_layout",
      "record D2D1SizeF { width: f32, height: f32 }",
      "@c_layout",
      "record D2D1PixelFormat { format: i32u, alpha_mode: i32u }",
      "@c_layout",
      "record D2D1RenderTargetProps { rt_type: i32, pixel_format: D2D1PixelFormat, dpi_x: f32, dpi_y: f32, usage: i32u, min_level: i32u }",
      "@c_layout",
      "record DWriteTextMetrics { left: f32, top: f32, width: f32, width_ws: f32, height: f32, layout_w: f32, layout_h: f32, max_bidi: i32u, line_count: i32u }",
      "",
      "@trusted",
      'extern "CoInitializeEx" def co_init :: i64 -> i32u -> i32',
      "@trusted",
      'extern "CoUninitialize" def co_uninit :: unit -> unit',
      "@trusted @link(\"user32\")",
      'extern "w25_gui_close_later" def close_later :: i32 -> unit',
      "",
      "@trusted",
      'extern interface IModalWindow : Com.IUnknown "b4db1657-70d7-485e-8e3e-6fcb5a5c1802" {',
      "    show :: Maybe<Hwnd> -> i32",
      "}",
      "@trusted",
      'extern interface IShellItem : Com.IUnknown "43826d1e-e718-42ee-bc55-a1e261c37bfe" {',
      "    bind_to_handler :: i64 -> ref Guid -> ref Guid -> Result<Com.IUnknown, i32>",
      "    get_parent :: unit -> Result<IShellItem, i32>",
      "    get_display_name :: i32u -> Result<ZString, i32>",
      "}",
      "@trusted",
      'extern interface IFileDialog : IModalWindow "42f85136-db7e-439c-85f1-e4075d135fc8" {',
      "    s04 :: i64 -> i32; s05 :: i64 -> i32; s06 :: i32u -> i32; s07 :: i64 -> i32; s08 :: i64 -> i32",
      "    set_options :: i32u -> i32",
      "    get_options :: ref mut i32u -> i32",
      "    s11 :: i64 -> i32; s12 :: i64 -> i32; s13 :: i64 -> i32; s14 :: i64 -> i32; s15 :: i64 -> i32; s16 :: i64 -> i32",
      "    set_title :: ref ZString -> i32",
      "    s18 :: i64 -> i32; s19 :: i64 -> i32",
      "    get_result :: unit -> Result<IShellItem, i32>",
      "}",
      "@trusted",
      'extern interface IFileOpenDialog : IFileDialog "d57c7288-d4ad-4768-be02-9d969532d960" {',
      "    s21 :: i64 -> i32; s22 :: i64 -> i32; s23 :: i64 -> i32; s24 :: i64 -> i32; s25 :: i64 -> i32; s26 :: i64 -> i32",
      "    get_results :: unit -> Result<Com.IUnknown, i32>",
      "    get_selected_items :: unit -> Result<Com.IUnknown, i32>",
      "}",
      "@trusted @link(\"shell32\")",
      'extern "SHCreateItemFromParsingName" def sh_create_item :: ref ZString -> Maybe<ref Com.IUnknown> -> Com.Iid<IShellItem> -> Result<IShellItem, i32>',
      "",
      "@trusted",
      'extern interface IWICBitmap : Com.IUnknown "00000121-a8f2-4877-ba0a-fd2b6645fb94" {}',
      "@trusted",
      'extern interface IWICImagingFactory : Com.IUnknown "ec5ec8a9-c395-4314-9c77-54d7a935ff70" {',
      "    w03 :: i64 -> i32; w04 :: i64 -> i32; w05 :: i64 -> i32; w06 :: i64 -> i32; w07 :: i64 -> i32",
      "    w08 :: i64 -> i32; w09 :: i64 -> i32; w10 :: i64 -> i32; w11 :: i64 -> i32; w12 :: i64 -> i32",
      "    w13 :: i64 -> i32; w14 :: i64 -> i32; w15 :: i64 -> i32; w16 :: i64 -> i32",
      "    create_bitmap :: i32u -> i32u -> ref Guid -> i32 -> Result<IWICBitmap, i32>",
      "}",
      "@trusted",
      'extern interface ID2D1SolidColorBrush : Com.IUnknown "2cd906a9-12e2-11dc-9fed-001143a055f9" {}',
      "@trusted",
      'extern interface ID2D1RenderTarget : Com.IUnknown "2cd90694-12e2-11dc-9fed-001143a055f9" {',
      "    r03 :: i64 -> i32; r04 :: i64 -> i32; r05 :: i64 -> i32; r06 :: i64 -> i32; r07 :: i64 -> i32",
      "    create_solid_color_brush :: ref D2D1ColorF -> i64 -> Result<ID2D1SolidColorBrush, i32>",
      "    r09 :: i64 -> i32; r10 :: i64 -> i32; r11 :: i64 -> i32; r12 :: i64 -> i32; r13 :: i64 -> i32; r14 :: i64 -> i32",
      "    draw_line :: D2D1Point2F -> D2D1Point2F -> ref ID2D1SolidColorBrush -> f32 -> i64 -> unit",
      "    r16 :: i64 -> i32; r17 :: i64 -> i32; r18 :: i64 -> i32; r19 :: i64 -> i32; r20 :: i64 -> i32",
      "    r21 :: i64 -> i32; r22 :: i64 -> i32; r23 :: i64 -> i32; r24 :: i64 -> i32; r25 :: i64 -> i32",
      "    r26 :: i64 -> i32; r27 :: i64 -> i32; r28 :: i64 -> i32; r29 :: i64 -> i32; r30 :: i64 -> i32",
      "    r31 :: i64 -> i32; r32 :: i64 -> i32; r33 :: i64 -> i32; r34 :: i64 -> i32; r35 :: i64 -> i32",
      "    r36 :: i64 -> i32; r37 :: i64 -> i32; r38 :: i64 -> i32; r39 :: i64 -> i32; r40 :: i64 -> i32",
      "    r41 :: i64 -> i32; r42 :: i64 -> i32; r43 :: i64 -> i32; r44 :: i64 -> i32; r45 :: i64 -> i32; r46 :: i64 -> i32",
      "    clear :: ref D2D1ColorF -> unit",
      "    begin_draw :: unit -> unit",
      "    end_draw :: i64 -> i64 -> i32",
      "    r50 :: i64 -> i32; r51 :: i64 -> i32; r52 :: i64 -> i32",
      "    get_size :: unit -> D2D1SizeF",
      "}",
      "@trusted",
      'extern interface ID2D1Factory : Com.IUnknown "06152247-6f50-465a-9245-118bfd3b6007" {',
      "    f03 :: i64 -> i32; f04 :: i64 -> i32; f05 :: i64 -> i32; f06 :: i64 -> i32; f07 :: i64 -> i32",
      "    f08 :: i64 -> i32; f09 :: i64 -> i32; f10 :: i64 -> i32; f11 :: i64 -> i32; f12 :: i64 -> i32",
      "    create_wic_bitmap_render_target :: ref IWICBitmap -> ref D2D1RenderTargetProps -> Result<ID2D1RenderTarget, i32>",
      "}",
      "@trusted @link(\"d2d1\")",
      'extern "D2D1CreateFactory" def d2d1_create_factory :: i32 -> Com.Iid<ID2D1Factory> -> i64 -> Result<ID2D1Factory, i32>',
      "",
      "@trusted",
      'extern interface IDWriteTextFormat : Com.IUnknown "9c906818-31d7-4fd3-a151-7c5e225db55a" {}',
      "@trusted",
      'extern interface IDWriteTextLayout : Com.IUnknown "53737037-6d14-410b-9bfe-0b182bb70961" {',
      "    t03 :: i64 -> i32; t04 :: i64 -> i32; t05 :: i64 -> i32; t06 :: i64 -> i32; t07 :: i64 -> i32",
      "    t08 :: i64 -> i32; t09 :: i64 -> i32; t10 :: i64 -> i32; t11 :: i64 -> i32; t12 :: i64 -> i32",
      "    t13 :: i64 -> i32; t14 :: i64 -> i32; t15 :: i64 -> i32; t16 :: i64 -> i32; t17 :: i64 -> i32",
      "    t18 :: i64 -> i32; t19 :: i64 -> i32; t20 :: i64 -> i32; t21 :: i64 -> i32; t22 :: i64 -> i32",
      "    t23 :: i64 -> i32; t24 :: i64 -> i32; t25 :: i64 -> i32; t26 :: i64 -> i32; t27 :: i64 -> i32",
      "    t28 :: i64 -> i32; t29 :: i64 -> i32; t30 :: i64 -> i32; t31 :: i64 -> i32; t32 :: i64 -> i32",
      "    t33 :: i64 -> i32; t34 :: i64 -> i32; t35 :: i64 -> i32; t36 :: i64 -> i32; t37 :: i64 -> i32",
      "    t38 :: i64 -> i32; t39 :: i64 -> i32; t40 :: i64 -> i32; t41 :: i64 -> i32; t42 :: i64 -> i32",
      "    t43 :: i64 -> i32; t44 :: i64 -> i32; t45 :: i64 -> i32; t46 :: i64 -> i32; t47 :: i64 -> i32",
      "    t48 :: i64 -> i32; t49 :: i64 -> i32; t50 :: i64 -> i32; t51 :: i64 -> i32; t52 :: i64 -> i32",
      "    t53 :: i64 -> i32; t54 :: i64 -> i32; t55 :: i64 -> i32; t56 :: i64 -> i32; t57 :: i64 -> i32",
      "    t58 :: i64 -> i32; t59 :: i64 -> i32",
      "    get_metrics :: ref mut DWriteTextMetrics -> i32",
      "}",
      "@trusted",
      'extern interface IDWriteFactory : Com.IUnknown "b859ee5a-d838-4b5b-a2e8-1adc7d93db48" {',
      "    d03 :: i64 -> i32; d04 :: i64 -> i32; d05 :: i64 -> i32; d06 :: i64 -> i32; d07 :: i64 -> i32",
      "    d08 :: i64 -> i32; d09 :: i64 -> i32; d10 :: i64 -> i32; d11 :: i64 -> i32; d12 :: i64 -> i32",
      "    d13 :: i64 -> i32; d14 :: i64 -> i32",
      "    create_text_format :: ref ZString -> i64 -> i32 -> i32 -> i32 -> f32 -> ref ZString -> Result<IDWriteTextFormat, i32>",
      "    d16 :: i64 -> i32; d17 :: i64 -> i32",
      "    @count(1, i32u)",
      "    create_text_layout :: ref string -> ref IDWriteTextFormat -> f32 -> f32 -> Result<IDWriteTextLayout, i32>",
      "}",
      "@trusted @link(\"dwrite\")",
      'extern "DWriteCreateFactory" def dwrite_create_factory :: i32 -> Com.Iid<IDWriteFactory> -> Result<IDWriteFactory, i32>',
      "",
      // Runs inside its own scope so every COM reference drops (`Release`) BEFORE `CoUninitialize`.
      "def run_com_sta :: ref string -> i32 = \\folder_path ->",
      '    let missing: Result<IFileOpenDialog, i32> = Com.create "00000000-1111-2222-3333-444444444444" 1i32u',
      "    let missing_ok = match missing with | Error hr -> hr == -2147221164i32 | Ok _ -> false",
      "    if !missing_ok then 10i32",
      "    else",
      '        let dlg_res: Result<IFileOpenDialog, i32> = Com.create "DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7" 1i32u',
      "        let dlg_ok = match dlg_res with",
      "            | Error _ -> false",
      "            | Ok dlg ->",
      '                let hr_title = IFileOpenDialog.set_title (ref dlg) (ZString.literal "Tsuzuri W25")',
      "                let mut opts = 0i32u",
      "                let hr_get = IFileOpenDialog.get_options (ref dlg) (ref mut opts)",
      "                let hr_set = IFileOpenDialog.set_options (ref dlg) (opts | 32i32u)",
      "                let before_show = IFileOpenDialog.get_result (ref dlg)",
      "                close_later 20i32",
      "                let show_hr = IFileOpenDialog.show (ref dlg) None",
      "                let after_cancel = IFileOpenDialog.get_result (ref dlg)",
      "                let as_fd: Result<IFileDialog, i32> = Com.cast (ref dlg)",
      "                let as_mw: Result<IModalWindow, i32> = Com.cast (ref dlg)",
      "                let as_unk: Result<Com.IUnknown, i32> = Com.cast (ref dlg)",
      "                let as_bad: Result<IShellItem, i32> = Com.cast (ref dlg)",
      "                let cast_ok = Result.is_ok (ref as_fd) && Result.is_ok (ref as_mw) && Result.is_ok (ref as_unk) && (match as_bad with | Error hr -> hr == -2147467262i32 | Ok _ -> false)",
      "                hr_title >= 0i32 && hr_get >= 0i32 && hr_set >= 0i32 && show_hr == -2147023673i32 && !Result.is_ok (ref before_show) && !Result.is_ok (ref after_cancel) && cast_ok",
      "        if !dlg_ok then 12i32",
      "        else",
      "            let shell_ok = match ZString.of folder_path with",
      "                | Error _ -> false",
      "                | Ok zpath ->",
      "                    match sh_create_item (ref zpath) None Com.iid with",
      "                    | Error _ -> false",
      "                    | Ok item ->",
      "                        match IShellItem.get_display_name (ref item) 0x80058000i32u with",
      "                        | Error _ -> false",
      "                        | Ok zout ->",
      "                            let out = ZString.str (ref zout)",
      "                            String.len (ref out) == String.len folder_path && String.has_pfx (ref out) folder_path",
      "            if !shell_ok then 14i32",
      "            else",
      '                let wic_res: Result<IWICImagingFactory, i32> = Com.create "317d06e8-5f24-433d-bdf7-79ce68d8abc2" 1i32u',
      "                let pbgra = Guid { data1: 0x6fddc324i32u, data2: 0x4e03i16u, data3: 0x4bfei16u, data4: [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x10] }",
      "                let d2d_ok = match (wic_res, d2d1_create_factory 0i32 Com.iid 0) with",
      "                    | (Ok wic, Ok d2d) ->",
      "                        match IWICImagingFactory.create_bitmap (ref wic) 64i32u 32i32u (ref pbgra) 2i32 with",
      "                        | Error _ -> false",
      "                        | Ok bmp ->",
      "                            let props = D2D1RenderTargetProps { rt_type: 0i32, pixel_format: D2D1PixelFormat { format: 87i32u, alpha_mode: 1i32u }, dpi_x: 96.0f32, dpi_y: 96.0f32, usage: 0i32u, min_level: 0i32u }",
      "                            match ID2D1Factory.create_wic_bitmap_render_target (ref d2d) (ref bmp) (ref props) with",
      "                            | Error _ -> false",
      "                            | Ok rt ->",
      "                                let sz = ID2D1RenderTarget.get_size (ref rt)",
      "                                let bg = D2D1ColorF { r: 0.1f32, g: 0.2f32, b: 0.3f32, a: 1.0f32 }",
      "                                let fg = D2D1ColorF { r: 1.0f32, g: 0.5f32, b: 0.0f32, a: 1.0f32 }",
      "                                match ID2D1RenderTarget.create_solid_color_brush (ref rt) (ref fg) 0 with",
      "                                | Error _ -> false",
      "                                | Ok brush ->",
      "                                    ID2D1RenderTarget.begin_draw (ref rt)",
      "                                    ID2D1RenderTarget.clear (ref rt) (ref bg)",
      "                                    ID2D1RenderTarget.draw_line (ref rt) (D2D1Point2F { x: 2.0f32, y: 3.0f32 }) (D2D1Point2F { x: 60.0f32, y: 28.0f32 }) (ref brush) 2.0f32 0",
      "                                    let end_hr = ID2D1RenderTarget.end_draw (ref rt) 0 0",
      "                                    end_hr == 0i32 && sz.width == 64.0f32 && sz.height == 32.0f32",
      "                    | _ -> false",
      "                if !d2d_ok then 15i32",
      "                else",
      "                    let dw_ok = match dwrite_create_factory 0i32 Com.iid with",
      "                        | Error _ -> false",
      "                        | Ok dw ->",
      '                            match IDWriteFactory.create_text_format (ref dw) (ZString.literal "Segoe UI") 0 400i32 0i32 5i32 16.0f32 (ZString.literal "en-us") with',
      "                            | Error _ -> false",
      "                            | Ok tf ->",
      '                                match IDWriteFactory.create_text_layout (ref dw) "Hello DirectWrite" (ref tf) 200.0f32 50.0f32 with',
      "                                | Error _ -> false",
      "                                | Ok tl ->",
      "                                    let mut m = DWriteTextMetrics { left: 0.0f32, top: 0.0f32, width: 0.0f32, width_ws: 0.0f32, height: 0.0f32, layout_w: 0.0f32, layout_h: 0.0f32, max_bidi: 0i32u, line_count: 0i32u }",
      "                                    let mhr = IDWriteTextLayout.get_metrics (ref tl) (ref mut m)",
      "                                    mhr == 0i32 && m.width > 0.0f32 && m.height > 0.0f32 && m.line_count >= 1i32u",
      "                    if !dw_ok then 16i32 else 42i32",
      "",
      "def main :: Array<string> -> i32 = \\args ->",
      '    let uninit: Result<IFileOpenDialog, i32> = Com.create "DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7" 1i32u',
      "    let uninit_ok = match uninit with | Error hr -> hr == -2147221008i32 | Ok _ -> false",
      "    if !uninit_ok then 9i32",
      "    else",
      "        let hr = co_init 0 2i32u",
      "        if hr < 0i32 then 8i32",
      "        else",
      "            let code = run_com_sta (ref args[0])",
      "            co_uninit ()",
      "            code",
      "",
    ].join("\n"),
  );

  // Notice: `-l ole32` is NOT passed on the CLI; driver adds `-lole32` automatically for `Com.create` / `Result<ZString, i32>`,
  // and `@link("shell32")` / `@link("d2d1")` / `@link("dwrite")` / `@link("user32")` add the remaining system libraries.
  for (const optimization of ["-O0", "-O3"]) {
    const exe = join(directory, `w25-com${optimization}.exe`);
    execute(compiler, ["build", w25Dir, "--no-cache", optimization, "--link", shimObj, "-o", exe]);
    const res = execute(exe, [probeFolder], false);
    assert.equal(res.status, 42, `W25 COM (${toolchainLabel} ${optimization}) failed with status ${res.status}:\n${res.stdout}\n${res.stderr}`);
  }
  if (!isBundledClang(clang)) {
    // W30 Phase 2: `--cf-guard checks` guards every COM vtable indirect call with `__guard_*_icall_fptr`.
    const exeChecks = join(directory, "w25-com-cfg-checks.exe");
    execute(compiler, ["build", w25Dir, "--no-cache", "-O3", "--cf-guard", "checks", "--link", shimObj, "-o", exeChecks]);
    const resChecks = execute(exeChecks, [probeFolder], false);
    assert.equal(resChecks.status, 42, `W25 COM --cf-guard checks failed with status ${resChecks.status}:\n${resChecks.stdout}\n${resChecks.stderr}`);
  }
  console.log(`Windows (${toolchainLabel}): W25 extern interface Phases 1-3 (IFileOpenDialog, IShellItem ZString out, WIC + Direct2D + DirectWrite) passed at -O0 and -O3`);

  // W26 Phases 1-3: Tsuzuri-implemented COM objects against real Windows COM APIs:
  // - Phase 1: IFileDialogEvents Advise/Unadvise on IFileOpenDialog
  // - Phase 2: multi-interface (IRawElementProviderSimple + IValueProvider) via WM_GETOBJECT + UiaReturnRawElementProvider
  // - Phase 3: IDropTarget (by-value PointL + ref mut i32u) via RegisterDragDrop / RevokeDragDrop
  const w26Dir = join(directory, "w26-com");
  mkdirSync(w26Dir, { recursive: true });
  writeFileSync(
    join(w26Dir, "Main.tz"),
    [
      "@c_layout",
      "record Variant {",
      "    vt: i16u,",
      "    reserved1: i16u,",
      "    reserved2: i16u,",
      "    reserved3: i16u,",
      "    data: i64,",
      "    extra: i64,",
      "}",
      "@c_layout",
      "record PointL { x: i32, y: i32 }",
      "",
      "@trusted",
      'extern interface IModalWindow : Com.IUnknown "b4db1657-70d7-485e-8e3e-6fcb5a5c1802" {',
      "    show :: i64 -> i32",
      "}",
      "@trusted",
      'extern interface IShellItem : Com.IUnknown "43826d1e-e718-42ee-bc55-a1e261c37bfe" {}',
      "@trusted",
      'extern interface IFileDialogEvents : Com.IUnknown "973510db-7d7f-452b-8975-74a85828d354" {',
      "    on_file_ok :: ref Com.IUnknown -> i32",
      "    on_folder_changing :: ref Com.IUnknown -> ref IShellItem -> i32",
      "    on_folder_change :: ref Com.IUnknown -> i32",
      "    on_selection_change :: ref Com.IUnknown -> i32",
      "    on_share_violation :: ref Com.IUnknown -> ref IShellItem -> ref mut i32 -> i32",
      "    on_type_change :: ref Com.IUnknown -> i32",
      "    on_overwrite :: ref Com.IUnknown -> ref IShellItem -> ref mut i32 -> i32",
      "}",
      "@trusted",
      'extern interface IFileDialog : IModalWindow "42f85136-db7e-439c-85f1-e4075d135fc8" {',
      "    s04 :: i64 -> i32; s05 :: i64 -> i32; s06 :: i32u -> i32",
      "    advise :: ref IFileDialogEvents -> ref mut i32u -> i32",
      "    unadvise :: i32u -> i32",
      "}",
      "@trusted",
      'extern interface IFileOpenDialog : IFileDialog "d57c7288-d4ad-4768-be02-9d969532d960" {}',
      "",
      "@trusted",
      'extern interface IRawElementProviderSimple : Com.IUnknown "d6dd68d1-86fd-4332-8666-9abedea2d24c" {',
      "    get_provider_options :: ref mut i32 -> i32",
      "    get_pattern_provider :: i32 -> Result<Maybe<Com.IUnknown>, i32>",
      "    get_property_value :: i32 -> ref mut Variant -> i32",
      "    get_host_raw_element_provider :: unit -> Result<Maybe<IRawElementProviderSimple>, i32>",
      "}",
      "@trusted",
      'extern interface IValueProvider : Com.IUnknown "c7935180-6fb3-4201-b174-7df73adbf64a" {',
      "    set_value :: i64 -> i32",
      "    get_value :: ref mut i64 -> i32",
      "    get_is_read_only :: ref mut i32 -> i32",
      "}",
      "@trusted",
      'extern interface IDropTarget : Com.IUnknown "00000122-0000-0000-c000-000000000046" {',
      "    drag_enter :: Maybe<ref Com.IUnknown> -> i32u -> PointL -> ref mut i32u -> i32",
      "    drag_over :: i32u -> PointL -> ref mut i32u -> i32",
      "    drag_leave :: unit -> i32",
      "    drop :: Maybe<ref Com.IUnknown> -> i32u -> PointL -> ref mut i32u -> i32",
      "}",
      "",
      "@trusted @link(\"ole32\")",
      'extern "OleInitialize" def ole_init :: i64 -> i32',
      "@trusted @link(\"ole32\")",
      'extern "OleUninitialize" def ole_uninit :: unit -> unit',
      "@trusted @link(\"ole32\")",
      'extern "RegisterDragDrop" def register_drag_drop :: i64 -> ref IDropTarget -> i32',
      "@trusted @link(\"ole32\")",
      'extern "RevokeDragDrop" def revoke_drag_drop :: i64 -> i32',
      "@trusted @link(\"uiautomationcore\")",
      'extern "UiaReturnRawElementProvider" def uia_return_provider :: i64 -> i64u -> i64 -> ref IRawElementProviderSimple -> i64',
      "@trusted @link(\"user32\")",
      'extern "w26_gui_hidden_window" def hidden_window :: FnPtr<i64 -> i32u -> i64u -> i64 -> i64> -> i64',
      "@trusted @link(\"user32\")",
      'extern "w12_gui_def_proc" def def_proc :: i64 -> i32u -> i64u -> i64 -> i64',
      "@trusted @link(\"user32\")",
      'extern "w12_gui_set_userdata" def set_userdata :: i64 -> i64 -> i64',
      "@trusted @link(\"user32\")",
      'extern "w12_gui_get_userdata" def get_userdata :: i64 -> i64',
      "@trusted @link(\"user32\")",
      'extern "w06_gui_send" def send_msg :: i64 -> i32u -> i64u -> i64 -> i64',
      "@trusted @link(\"user32\")",
      'extern "w12_gui_destroy" def destroy_win :: i64 -> i64',
      "",
      "def fde_ok :: ref IFileDialogEvents -> i64 -> ref Com.IUnknown -> i32 = \\_s _t _fd -> -2147467263",
      "def fde_fc :: ref IFileDialogEvents -> i64 -> ref Com.IUnknown -> ref IShellItem -> i32 = \\_s _t _fd _si -> -2147467263",
      "def fde_sv :: ref IFileDialogEvents -> i64 -> ref Com.IUnknown -> ref IShellItem -> ref mut i32 -> i32 = \\_s _t _fd _si _r -> -2147467263",
      "",
      "def uia_opts :: ref IRawElementProviderSimple -> i64 -> ref mut i32 -> i32 = \\_s _t out ->",
      "    deref out = 2",
      "    0",
      "def uia_pattern :: ref IRawElementProviderSimple -> i64 -> i32 -> Result<Maybe<Com.IUnknown>, i32> = \\self _t pid ->",
      "    if pid == 10002 then",
      "        match Com.cast (self) with",
      "        | Ok (vp: IValueProvider) ->",
      "            match Com.cast (ref vp) with",
      "            | Ok unk -> Ok (Some unk)",
      "            | Error hr -> Error hr",
      "        | Error hr -> Error hr",
      "    else",
      "        Ok None",
      "def uia_prop :: ref IRawElementProviderSimple -> i64 -> i32 -> ref mut Variant -> i32 = \\_s _t _pid out ->",
      "    deref out = Variant { vt: 0i16u, reserved1: 0i16u, reserved2: 0i16u, reserved3: 0i16u, data: 0, extra: 0 }",
      "    0",
      "def uia_host :: ref IRawElementProviderSimple -> i64 -> Result<Maybe<IRawElementProviderSimple>, i32> = \\_s _t -> Ok None",
      "",
      "def val_set :: ref IValueProvider -> i64 -> i64 -> i32 = \\_s _t _v -> -2147467263",
      "def val_get :: ref IValueProvider -> i64 -> ref mut i64 -> i32 = \\_s _t out ->",
      "    deref out = 0",
      "    0",
      "def val_ro :: ref IValueProvider -> i64 -> ref mut i32 -> i32 = \\_s _t out ->",
      "    deref out = 1",
      "    0",
      "",
      "def dt_enter :: ref IDropTarget -> i64 -> Maybe<ref Com.IUnknown> -> i32u -> PointL -> ref mut i32u -> i32 = \\_s _t _d _k _pt eff ->",
      "    deref eff = 1i32u",
      "    0",
      "def dt_over :: ref IDropTarget -> i64 -> i32u -> PointL -> ref mut i32u -> i32 = \\_s _t _k _pt eff ->",
      "    deref eff = 1i32u",
      "    0",
      "def dt_leave :: ref IDropTarget -> i64 -> i32 = \\_s _t -> 0",
      "def dt_drop :: ref IDropTarget -> i64 -> Maybe<ref Com.IUnknown> -> i32u -> PointL -> ref mut i32u -> i32 = \\_s _t _d _k _pt eff ->",
      "    deref eff = 1i32u",
      "    0",
      "",
      "def make_uia_provider :: i64 -> IRawElementProviderSimple = \\tok ->",
      "    let raw_m = IRawElementProviderSimple.Methods {",
      "        get_provider_options: FnPtr.of uia_opts,",
      "        get_pattern_provider: FnPtr.of uia_pattern,",
      "        get_property_value: FnPtr.of uia_prop,",
      "        get_host_raw_element_provider: FnPtr.of uia_host,",
      "    }",
      "    let val_m = IValueProvider.Methods {",
      "        set_value: FnPtr.of val_set,",
      "        get_value: FnPtr.of val_get,",
      "        get_is_read_only: FnPtr.of val_ro,",
      "    }",
      "    Com.object tok (raw_m, val_m)",
      "",
      "def w26_wndproc :: i64 -> i32u -> i64u -> i64 -> i64 = \\hwnd msg wparam lparam ->",
      "    if msg == 61i32u && lparam == -25 then",
      "        let tok = get_userdata hwnd",
      "        if tok != 0 then",
      "            let prov = make_uia_provider tok",
      "            uia_return_provider hwnd wparam lparam (ref prov)",
      "        else",
      "            def_proc hwnd msg wparam lparam",
      "    else",
      "        def_proc hwnd msg wparam lparam",
      "",
      "def run_w26_sta :: unit -> i32 = \\() ->",
      "    let zero: i64 = 0",
      "    let state = Anchor.create zero",
      "    let tok = Anchor.token (ref state)",
      "    // Phase 1: IFileDialogEvents Advise/Unadvise on real IFileOpenDialog",
      '    let dlg_res: Result<IFileOpenDialog, i32> = Com.create "DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7" 1i32u',
      "    let p1_ok = match dlg_res with",
      "        | Error _ -> false",
      "        | Ok dlg ->",
      "            let ev_m = IFileDialogEvents.Methods {",
      "                on_file_ok: FnPtr.of fde_ok,",
      "                on_folder_changing: FnPtr.of fde_fc,",
      "                on_folder_change: FnPtr.of fde_ok,",
      "                on_selection_change: FnPtr.of fde_ok,",
      "                on_share_violation: FnPtr.of fde_sv,",
      "                on_type_change: FnPtr.of fde_ok,",
      "                on_overwrite: FnPtr.of fde_sv,",
      "            }",
      "            let ev: IFileDialogEvents = Com.object tok ev_m",
      "            let mut cookie = 0i32u",
      "            let hr_adv = IFileOpenDialog.advise (ref dlg) (ref ev) (ref mut cookie)",
      "            let hr_unadv = IFileOpenDialog.unadvise (ref dlg) cookie",
      "            hr_adv == 0 && hr_unadv == 0 && cookie != 0i32u",
      "    if !p1_ok then 21",
      "    else",
      "        // Phase 2 & 3: hidden non-message-only window + WM_GETOBJECT (UIA) + RegisterDragDrop/RevokeDragDrop",
      "        let hwnd = hidden_window (FnPtr.of w26_wndproc)",
      "        if hwnd == 0 then 22",
      "        else",
      "            let _ = set_userdata hwnd tok",
      "            let uia_res = send_msg hwnd 61i32u 0i64u (-25)",
      "            let dt_m = IDropTarget.Methods {",
      "                drag_enter: FnPtr.of dt_enter,",
      "                drag_over: FnPtr.of dt_over,",
      "                drag_leave: FnPtr.of dt_leave,",
      "                drop: FnPtr.of dt_drop,",
      "            }",
      "            let dt: IDropTarget = Com.object tok dt_m",
      "            let hr_reg = register_drag_drop hwnd (ref dt)",
      "            let hr_rev = revoke_drag_drop hwnd",
      "            let _ = set_userdata hwnd 0",
      "            let _ = destroy_win hwnd",
      "            if uia_res == 0 then 23",
      "            else if hr_reg != 0 then 24 else if hr_rev != 0 then 25 else 42",
      "",
      "def main :: unit -> i32 = \\() ->",
      "    let hr = ole_init 0",
      "    if hr < 0 then 20",
      "    else",
      "        let code = run_w26_sta ()",
      "        ole_uninit ()",
      "        code",
      "",
    ].join("\n"),
  );
  for (const optimization of ["-O0", "-O3"]) {
    const exe = join(directory, `w26-com${optimization}.exe`);
    execute(compiler, ["build", w26Dir, "--no-cache", optimization, "--link", shimObj, "-o", exe]);
    const res = execute(exe, [], false);
    assert.equal(res.status, 42, `W26 COM (${toolchainLabel} ${optimization}) failed with status ${res.status}:\n${res.stdout}\n${res.stderr}`);
  }
  if (!isBundledClang(clang)) {
    const exeChecks = join(directory, "w26-com-cfg-checks.exe");
    execute(compiler, ["build", w26Dir, "--no-cache", "-O3", "--cf-guard", "checks", "--link", shimObj, "-o", exeChecks]);
    const resChecks = execute(exeChecks, [], false);
    assert.equal(resChecks.status, 42, `W26 COM --cf-guard checks failed with status ${resChecks.status}:\n${resChecks.stdout}\n${resChecks.stderr}`);
  }
  console.log(`Windows (${toolchainLabel}): W26 Com.object Phases 1-3 (IFileDialogEvents, UIA WM_GETOBJECT, IDropTarget RegisterDragDrop) passed at -O0 and -O3`);
}

export function runHardeningStage(compiler, clang, directory) {
  const bundled = isBundledClang(clang);
  const toolchainLabel = bundled ? "bundled MinGW" : "LLVM MSVC";
  const isX64 = process.arch === "x64";
  const diag = (result) => JSON.parse(result.stderr.trim().split("\n").filter((line) => line.startsWith("{")).pop());

  const helloDir = join(directory, "w30-hello");
  mkdirSync(helloDir, { recursive: true });
  writeFileSync(join(helloDir, "Main.tz"), "def main :: unit -> i32 = \\() -> 42i32\n");

  const requiredPeChars = [
    "IMAGE_DLL_CHARACTERISTICS_DYNAMIC_BASE",
    "IMAGE_DLL_CHARACTERISTICS_HIGH_ENTROPY_VA",
    "IMAGE_DLL_CHARACTERISTICS_NX_COMPAT",
  ];

  for (const optimization of ["-O0", "-O3"]) {
    for (const [label, src, expectedCode] of [
      ["hello", helloDir, 42],
      ["tzroutines", join(repository, "examples/tzroutines"), 0],
    ]) {
      const exe = join(directory, `w30-${label}${optimization}.exe`);
      execute(compiler, ["build", src, "--no-cache", optimization, "-o", exe]);
      const run = execute(exe, [], false);
      assert.equal(run.status, expectedCode, `W30 ${label} ${optimization} (${toolchainLabel}): ${run.stderr}`);
      if (label === "tzroutines") assert.equal(run.stdout, "21325334000\n");

      const headers = peHeaders(exe);
      for (const req of requiredPeChars) {
        assert.ok(
          headers.dllCharacteristics.includes(req),
          `W30 ${label} ${optimization} (${toolchainLabel}) missing ${req}: ${headers.dllCharacteristics.join(", ")}`,
        );
      }
      const extChars = peExtendedCharacteristics(exe);
      const loadCfg = peLoadConfig(exe);
      if (bundled) {
        assert.ok(!extChars.includes("IMAGE_DLL_CHARACTERISTICS_EX_CET_COMPAT"));
        assert.ok(!headers.dllCharacteristics.includes("IMAGE_DLL_CHARACTERISTICS_GUARD_CF"));
      } else {
        assert.equal(
          extChars.includes("IMAGE_DLL_CHARACTERISTICS_EX_CET_COMPAT"),
          isX64,
          `W30 CET compat mismatch on ${process.arch}: ${extChars.join(", ")}`,
        );
        assert.ok(
          headers.dllCharacteristics.includes("IMAGE_DLL_CHARACTERISTICS_GUARD_CF"),
          `W30 ${label} ${optimization} missing GUARD_CF: ${headers.dllCharacteristics.join(", ")}`,
        );
        assert.ok(loadCfg !== null && loadCfg.guardCFFunctionCount > 0, `W30 ${label} ${optimization} GuardCFFunctionCount=0`);
      }
    }
  }

  // Unavailable explicit flags fail with E2000 `windows_hardening_unavailable`.
  const objCetErr = diag(
    execute(compiler, ["build", helloDir, "--emit", "object", "--cet-compat", "on", "-o", join(directory, "w30-bad.obj"), "--json"], false),
  );
  assert.equal(objCetErr.code, "E2000");
  assert.equal(objCetErr.kind, "windows_hardening_unavailable");

  if (bundled) {
    for (const badArgs of [
      ["--cet-compat", "on"],
      ["--cf-guard", "tables"],
      ["--cf-guard", "checks"],
    ]) {
      const err = diag(
        execute(compiler, ["build", helloDir, ...badArgs, "-o", join(directory, "w30-bundled-bad.exe"), "--json"], false),
      );
      assert.equal(err.code, "E2000");
      assert.equal(err.kind, "windows_hardening_unavailable");
    }
    console.log(`Windows (${toolchainLabel}): W30 PE ASLR/DEP invariants and unavailable hardening diagnostics passed`);
    return;
  }

  if (!isX64) {
    const armCetErr = diag(
      execute(compiler, ["build", helloDir, "--cet-compat", "on", "-o", join(directory, "w30-arm-cet.exe"), "--json"], false),
    );
    assert.equal(armCetErr.code, "E2000");
    assert.equal(armCetErr.kind, "windows_hardening_unavailable");
  }
  const armTargetErr = diag(
    execute(
      compiler,
      ["build", helloDir, "--target", "aarch64-pc-windows-msvc", "--cet-compat", "on", "-o", join(directory, "w30-cross-arm.exe"), "--json"],
      false,
    ),
  );
  assert.equal(armTargetErr.code, "E2000");
  assert.equal(armTargetErr.kind, "windows_hardening_unavailable");

  // `--cet-compat off` and `--cf-guard off` omit the respective PE markers.
  const unhardenedExe = join(directory, "w30-off.exe");
  execute(compiler, ["build", helloDir, "--no-cache", "-O3", "--cet-compat", "off", "--cf-guard", "off", "-o", unhardenedExe]);
  assert.equal(execute(unhardenedExe, [], false).status, 42);
  assert.ok(!peExtendedCharacteristics(unhardenedExe).includes("IMAGE_DLL_CHARACTERISTICS_EX_CET_COMPAT"));
  assert.ok(!peHeaders(unhardenedExe).dllCharacteristics.includes("IMAGE_DLL_CHARACTERISTICS_GUARD_CF"));

  // W05 `--emit shared` DLL receives the same default hardening flags.
  const dllDir = join(directory, "w30-dll");
  mkdirSync(dllDir, { recursive: true });
  writeFileSync(join(dllDir, "Main.tz"), "export def twice :: i64 -> i64\nfn twice x = x * 2\n");
  const dllPath = join(directory, "w30_lib.dll");
  execute(compiler, ["build", dllDir, "--no-cache", "-O3", "--emit", "shared", "-o", dllPath]);
  const dllHeaders = peHeaders(dllPath);
  for (const req of [...requiredPeChars, "IMAGE_DLL_CHARACTERISTICS_GUARD_CF"]) {
    assert.ok(dllHeaders.dllCharacteristics.includes(req), `W30 DLL missing ${req}`);
  }
  assert.equal(peExtendedCharacteristics(dllPath).includes("IMAGE_DLL_CHARACTERISTICS_EX_CET_COMPAT"), isX64);
  assert.ok((peLoadConfig(dllPath)?.guardCFFunctionCount ?? 0) > 0);

  // `--cf-guard checks`: IR carries `cfguard` 2, object references `__guard_*_icall_fptr`, and execution succeeds.
  const checksDir = join(directory, "w30-checks-src");
  mkdirSync(checksDir, { recursive: true });
  writeFileSync(
    join(checksDir, "Main.tz"),
    [
      "def inc2 :: i64 -> i64 = \\x -> x + 2",
      "def inc3 :: i64 -> i64 = \\x -> x + 3",
      "export def call_probe :: i64 -> i64 = \\idx ->",
      "    let fs = [inc2, inc3]",
      "    fs[idx] 40",
      "def main :: unit -> i32 = \\() -> (call_probe 0) as i32",
      "",
    ].join("\n"),
  );
  const checksIr = join(directory, "w30-checks.ll");
  execute(compiler, ["build", checksDir, "--no-cache", "-O3", "--cf-guard", "checks", "--emit", "llvm", "-o", checksIr]);
  assert.match(readFileSync(checksIr, "utf8"), /!\{i32 2, !"cfguard", i32 2\}/);
  const checksObj = join(directory, "w30-checks.obj");
  execute(compiler, ["build", checksDir, "--no-cache", "-O3", "--cf-guard", "checks", "--emit", "object", "-o", checksObj]);
  const llvmNmCandidate = join(dirname(clang), "llvm-nm.exe");
  const nmTool = existsSync(llvmNmCandidate) ? llvmNmCandidate : "llvm-nm";
  assert.match(execute(nmTool, [checksObj]).stdout, /__guard_(?:dispatch|check)_icall_fptr/);
  const checksExe = join(directory, "w30-checks.exe");
  execute(compiler, ["build", checksDir, "--no-cache", "-O3", "--cf-guard", "checks", "-o", checksExe]);
  assert.equal(execute(checksExe, [], false).status, 42);

  // POSIX & WASM `--emit llvm` are untouched (no `cfguard` module flag).
  const linuxIr = join(directory, "w30-linux.ll");
  execute(compiler, ["build", helloDir, "--no-cache", "--target", "x86_64-unknown-linux-gnu", "--emit", "llvm", "-o", linuxIr]);
  assert.doesNotMatch(readFileSync(linuxIr, "utf8"), /cfguard/);
  const wasmIr = join(directory, "w30-wasm.ll");
  execute(compiler, ["build", helloDir, "--no-cache", "--target", "wasm32", "--emit", "llvm", "-o", wasmIr]);
  assert.doesNotMatch(readFileSync(wasmIr, "utf8"), /cfguard/);

  // Windows `--emit object` carries `.gfids$y` and runs cleanly when called via a CFG-checked indirect call in a `/guard:cf` C host.
  const cbObjDir = join(directory, "w30-cb-obj");
  mkdirSync(cbObjDir, { recursive: true });
  writeFileSync(
    join(cbObjDir, "Main.tz"),
    [
      "extern def register_cb :: (i64 -> i64) -> i64",
      "def on_event :: i64 -> i64 = \\x -> x + 2",
      "export def run_cb :: i64 = register_cb on_event",
      "",
    ].join("\n"),
  );
  const cbObj = join(directory, "w30-cb.obj");
  execute(compiler, ["build", cbObjDir, "--no-cache", "-O3", "--emit", "object", "-o", cbObj]);
  assert.ok(peSections(cbObj).includes(".gfids$y"), `W30 object missing .gfids$y: ${peSections(cbObj).join(", ")}`);
  const cbHostC = join(directory, "w30_cb_host.c");
  writeFileSync(
    cbHostC,
    [
      "#undef NDEBUG",
      "#include <stdint.h>",
      "extern int64_t tz_run_cb(void);",
      "int64_t tsuzuri_host_Main_register_cb(int64_t (*cb)(int64_t)) {",
      "  int64_t (* volatile fp)(int64_t) = cb;",
      "  return fp(40);",
      "}",
      "int main(void) { return tz_run_cb() == 42 ? 0 : 1; }",
      "",
    ].join("\n"),
  );
  const cbHostExe = join(directory, "w30-cb-host.exe");
  execute(clang, [...msvcNativeFlags(), "-O2", "-Xclang", "-cfguard", "-Xlinker", "/guard:cf", cbHostC, cbObj, "-o", cbHostExe]);
  execute(cbHostExe, []);

  // Hardware CET User Shadow Stack + W35 `Domain.run` (`setjmp` / `longjmp` `.gljmp$y`) verification.
  const cetProbeC = join(directory, "w30_cet_probe.c");
  writeFileSync(
    cetProbeC,
    [
      "#include <windows.h>",
      "#include <stdint.h>",
      "int32_t w30_cet_available(void) {",
      "  typedef BOOL (WINAPI *pfn_cet)(DWORD);",
      "  HMODULE k32 = GetModuleHandleW(L\"kernel32.dll\");",
      "  pfn_cet fn = k32 ? (pfn_cet)(void *)GetProcAddress(k32, \"IsUserCetAvailableInEnvironment\") : NULL;",
      "  return fn && fn(0) ? 1 : 0;",
      "}",
      "int32_t w30_shadow_stack_enabled(void) {",
      "  PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY pol;",
      "  ZeroMemory(&pol, sizeof pol);",
      "  if (!GetProcessMitigationPolicy(GetCurrentProcess(), ProcessUserShadowStackPolicy, &pol, sizeof pol)) return 0;",
      "  return pol.EnableUserShadowStack ? 1 : 0;",
      "}",
      "",
    ].join("\n"),
  );
  const cetProbeObj = join(directory, "w30_cet_probe.obj");
  execute(clang, [...msvcNativeFlags(), "-O2", "-Xclang", "-cfguard-no-checks", "-c", cetProbeC, "-o", cetProbeObj]);
  const cetDomainDir = join(directory, "w30-cet-domain");
  mkdirSync(cetDomainDir, { recursive: true });
  writeFileSync(
    join(cetDomainDir, "Main.tz"),
    [
      "@trusted",
      'extern "w30_cet_available" def cet_available :: unit -> i32',
      "@trusted",
      'extern "w30_shadow_stack_enabled" def shadow_enabled :: unit -> i32',
      "pure def div_trap :: i64 -> i64 = \\x -> 100 / x",
      "def main :: unit -> i32 = \\() ->",
      "    let caught = match Domain.run (\\() -> div_trap 0) with | Ok _ -> 0i32 | Error _ -> 10i32",
      "    let ok_val = match Domain.run (\\() -> div_trap 5) with | Ok v -> v as i32 | Error _ -> 0i32",
      "    caught + ok_val + cet_available () * 2i32 + shadow_enabled ()",
      "",
    ].join("\n"),
  );
  for (const [label, extraFlags, expectShadowWhenAvailable] of [
    ["default", [], isX64],
    ["cet-off", ["--cet-compat", "off"], false],
    ["cfg-checks", ["--cf-guard", "checks"], isX64],
  ]) {
    const exe = join(directory, `w30-cet-domain-${label}.exe`);
    execute(compiler, ["build", cetDomainDir, "--no-cache", "-O3", ...extraFlags, "--link", cetProbeObj, "-o", exe]);
    const code = execute(exe, [], false).status;
    // code = 30 + 2 * cet_avail + shadow_enabled
    const cetAvail = code >= 32;
    const shadowOn = (code - 30 - (cetAvail ? 2 : 0)) === 1;
    assert.ok(code === 30 || code === 32 || code === 33, `unexpected w30-cet-domain-${label} status: ${code}`);
    if (cetAvail) {
      assert.equal(shadowOn, expectShadowWhenAvailable, `W30 shadow stack mismatch for ${label}: cetAvail=${cetAvail} shadowOn=${shadowOn}`);
    }
    if (label === "default") {
      console.log(`Windows (${toolchainLabel}): W30 CET hardware available=${cetAvail}, EnableUserShadowStack=${shadowOn}`);
    }
  }
  console.log(`Windows (${toolchainLabel}): W30 hardening Phases 1-2 (ASLR/DEP, CET, CFG tables & checks, DLL, .gfids$y, Domain.run) passed`);
}

function runUcrtArgumentsDifferential(compiler, clang, directory) {
  const toolchainLabel = isBundledClang(clang) ? "bundled MinGW" : "LLVM MSVC";
  const refFlags = isBundledClang(clang) ? [...cCompileFlags(clang), "-municode"] : cCompileFlags(clang);
  const refExe = join(directory, "arguments_reference.exe");
  execute(clang, [...refFlags, "-O1", join(repository, "tests/arguments_reference.c"), "-o", refExe]);

  const tzDir = join(directory, "w33-arguments");
  mkdirSync(tzDir, { recursive: true });
  writeFileSync(
    join(tzDir, "Main.tz"),
    'def main :: Array<string> -> i32 = \\args ->\n    let separator = "]["\n    do! IO.puts ("[" + String.join (ref separator) (ref args) + "]")\n    args.length as i32\n',
  );
  const tzExes = ["-O0", "-O3"].map((optimization) => {
    const out = join(directory, `w33-arguments${optimization}.exe`);
    execute(compiler, ["build", tzDir, "--no-cache", optimization, "-o", out]);
    return [optimization, out];
  });

  const argv0Cases = [
    ["app", ""],
    ["  app", "x"],
    ['"C:\\Program Files\\app.exe"', "a"],
    ['C:\\dir\\"x y"', "z"],
    ['""', "a"],
  ];
  const tails = [
    "",
    "a b",
    "\t a\t\tb ",
    '"arg1 arg2 arg3"',
    'a "b c d" e',
    '""arg1 arg2 arg3""',
    'a "" b',
    'a"b c"d',
    'a\\"b',
    '"a\\" b"',
    '"a\\" b',
    '"C:\\dir\\"',
    '"C:\\dir\\\\"',
    'C:\\dir\\ x',
    'C:\\dir\\ "x\\\\"',
    'a\\\\\\\\"b c"',
    '"a\\\\\\"b c"',
    '\\\\"',
    '\\"',
    '"',
    '"""',
    '""""',
    '"""""',
    '"a""b"',
    '"x""y"z"',
    '"a"" b"',
    '"a\\\\""b"',
    'a\\\\"b',
    'x\\y \\\\server\\share',
    "a\\",
    "a\nb",
    '"unterminated b',
    "\u65e5\u672c \"\u{1F600} x\"",
  ];
  const pairs = [
    ...argv0Cases,
    ...tails.map((tail) => ["app", tail]),
  ];
  const runRaw = (exe, argv0, tail) => {
    const childArgs = tail === "" ? [""] : [tail];
    const res = spawnSync(exe, childArgs, {
      encoding: "utf8",
      windowsVerbatimArguments: true,
      argv0,
      timeout: 60_000,
      maxBuffer: 4 * 1024 * 1024,
    });
    assert.ifError(res.error);
    return res;
  };

  for (const [argv0, tail] of pairs) {
    const refRes = runRaw(refExe, argv0, tail);
    assert.ok(refRes.status !== null && refRes.status < 250, `reference failed on ${JSON.stringify([argv0, tail])}: status=${refRes.status}`);
    for (const [optimization, tzExe] of tzExes) {
      const tzRes = runRaw(tzExe, argv0, tail);
      assert.equal(
        tzRes.stdout,
        refRes.stdout,
        `W33 stdout mismatch (${toolchainLabel} ${optimization}) for argv0=${JSON.stringify(argv0)} tail=${JSON.stringify(tail)}`,
      );
      assert.equal(
        tzRes.status,
        refRes.status,
        `W33 exit code mismatch (${toolchainLabel} ${optimization}) for argv0=${JSON.stringify(argv0)} tail=${JSON.stringify(tail)}`,
      );
    }
  }
  console.log(`Windows (${toolchainLabel}): W33 command-line splitting matches UCRT wmain across ${pairs.length} raw command lines at -O0 and -O3`);
}

if (isMain) {
  if (process.platform !== "win32") throw new Error("Windows E2E requires a Windows host; use TSUZURI_WINDOWS_SDK cargo test --test windows for cross-link validation");
  const args = process.argv.slice(2);
  let stage = null;
  const positional = [];
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--stage") {
      stage = args[++i];
    } else {
      positional.push(args[i]);
    }
  }
  const compiler = resolve(positional[0] ?? join(repository, "target/release/tsuzuri.exe"));
  for (const name of ["TSUZURI_CLANG", "TSUZURI_WASM_LD"]) {
    if (/[\\/]/.test(process.env[name] ?? "")) process.env[name] = resolve(process.env[name]);
  }
  process.chdir(repository);
  const clang = currentClang();
  assert.ok(["x64", "arm64"].includes(process.arch), `unsupported Windows architecture: ${process.arch}`);
  const named = `${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`;
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-windows-"));
  const nativeFlags = msvcNativeFlags();
  const cli = (cliArgs, success, env, input) => execute(compiler, cliArgs, success, env, input);
  // Warnings come first on stderr as JSON lines; the error that --json reports is the last one.
  const diagnostic = (result) => JSON.parse(result.stderr.trim().split("\n").filter((line) => line.startsWith("{")).pop());
  try {
    if (stage === "gui") {
      runGuiStage(compiler, clang, directory);
    } else if (stage !== null) {
      throw new Error(`unknown --stage '${stage}'; expected gui`);
    } else {
  const project = join(directory, "console");
  mkdirSync(project);
  const input = join(project, "Main.tz");
  writeFileSync(input, 'let text = "\u65e5\u672c\u8a9e"\nDebug.print (ref text)\n42\n');
  for (const optimization of [0, 3]) {
    const flags = [`-O${optimization}`];
    const run = cli(["run", input, ...flags]);
    assert.equal(run.stdout, "42\n");
    assert.ok(run.stderr.includes("\u65e5\u672c\u8a9e\n"));
    const executable = join(directory, `console-${optimization}.exe`);
    cli(["build", input, "-o", executable, ...flags]);
    cli(["build", input, "-o", executable, ...flags]);
    const previous = readFileSync(executable);
    const failed = cli(["build", input, "-o", executable, ...flags, "--json"], false, { TSUZURI_CLANG: join(directory, "missing-clang.exe") });
    assert.equal(diagnostic(failed).code, "E2002");
    assert.deepEqual(readFileSync(executable), previous);
    // Routine.scope and Parallel on the tzroutine scheduler (TZ12); the scheduler's own C tests on fibers are
    // tests/tzroutine_runtime.mjs, which the Windows job runs too.
    assert.equal(cli(["run", "examples/tzroutines", ...flags]).stdout, "21325334000\n");
    assert.equal(cli(["run", "examples/control", ...flags]).stdout, "42\n");
    // The LLVM output of a program that spawns, linked by a host with src/runtime/tzroutine.c.
    const ir = join(directory, `tzroutine-${optimization}.ll`);
    cli(["build", "tests/fixtures/tzroutine/Main.tz", "--emit", "llvm", "--trap-info", "-o", ir, ...flags]);
    assert.match(readFileSync(ir, "utf8"), /define dllexport i64 @tz_sum_atomic/);
    const host = join(directory, "host.c");
    writeFileSync(host, '#include <stdint.h>\n#include <assert.h>\nextern int64_t tz_sum_atomic(int64_t), tz_nested(int64_t), tz_moves_owned(void), tz_go_owned(void), tz_counts(void);\nint main(void) { assert(tz_sum_atomic(100) == 4950); assert(tz_nested(10) == 2047); assert(tz_moves_owned() == 13); assert(tz_go_owned() == 11); assert(tz_counts() == 1); return 0; }\n');
    const spawning = join(directory, `tzroutine-${optimization}.exe`);
    execute(clang, [...nativeFlags, ...flags, host, ir, "src/runtime/tzroutine.c", "-o", spawning]);
    execute(spawning, []);
    const rejected = cli(["build", "tests/fixtures/tzroutine/Main.tz", "--emit", "object", "-o", join(directory, "rejected.obj"), "--json"], false);
    assert.equal(diagnostic(rejected).code, "E2002");
  }
  const osObjDir = join(directory, "os-obj");
  mkdirSync(osObjDir);
  writeFileSync(join(osObjDir, "Main.tz"), 'def main :: unit -> i32 = \\() ->\n    let! _ = File.reads "missing.txt"\n    0\n');
  const osObjRejected = cli(["build", osObjDir, "--emit", "object", "--no-cache", "-o", join(directory, "os-obj.obj"), "--json"], false);
  assert.equal(diagnostic(osObjRejected).code, "E2002");
  assert.match(diagnostic(osObjRejected).message, /operating-system runtime/);
  const alias = join(directory, "source-alias.ll");
  linkSync(input, alias);
  const protectedResult = cli(["build", input, "--emit", "llvm", "-o", alias, "--json"], false);
  assert.equal(diagnostic(protectedResult).code, "E2003");
  const library = join(directory, "library");
  mkdirSync(library);
  writeFileSync(join(library, "Main.tz"), "export def answer :: i64\nfn answer = 42\n");
  const object = join(directory, "answer.obj");
  cli(["build", library, "--emit", "object", "-o", object]);
  const host = join(directory, "answer.c");
  writeFileSync(host, "#include <stdint.h>\nextern int64_t tz_answer(void);\nint main(void) { return tz_answer() == 42 ? 0 : 1; }\n");
  const executable = join(directory, "answer.exe");
  execute(clang, [...nativeFlags, host, object, "-o", executable]);
  execute(executable, []);

  // W39: multiple runtime-free Tsuzuri objects share weak definitions via `comdat any` across lld-link and link.exe at -O0 and -O3.
  const msvcLinkFlags = nativeFlags.map((flag) => (flag === "-fuse-ld=lld" ? "-fuse-ld=link" : flag));
  const llvmNm = join(dirname(clang), process.platform === "win32" ? "llvm-nm.exe" : "llvm-nm");
  const nmTool = existsSync(llvmNm) ? llvmNm : "llvm-nm";
  assert.doesNotMatch(execute(nmTool, [object]).stdout, /\.weak\.\S+\.default\./, "COFF object must not emit object-specific .weak.*.default.* symbols");
  const multiTwice = join(directory, "multi-twice");
  const multiTag = join(directory, "multi-tag");
  const multiPad = join(directory, "multi-pad");
  for (const dir of [multiTwice, multiTag, multiPad]) mkdirSync(dir);
  writeFileSync(
    join(multiTwice, "Main.tz"),
    [
      "export def twice :: i64 -> i64",
      "fn twice x = x * 2",
      "export def wide_div :: i64 -> i64 -> i64",
      "fn wide_div a b = (((a as i128) * 1000000000000i128) / (b as i128)) as i64",
      "",
    ].join("\n"),
  );
  writeFileSync(
    join(multiTag, "Main.tz"),
    "export def make_tag :: i64 -> [ubyte]\nfn make_tag n = Array.init n (\\i -> (65 + i) as ubyte)\n",
  );
  writeFileSync(
    join(multiPad, "Main.tz"),
    "export def make_pad :: i64 -> [ubyte]\nfn make_pad n = Array.init n (\\i -> (97 + i) as ubyte)\n",
  );
  const tagHeader = join(directory, "multi_tag.h");
  const padHeader = join(directory, "multi_pad.h");
  cli(["build", multiTag, "--emit", "header", "-o", tagHeader]);
  cli(["build", multiPad, "--emit", "header", "-o", padHeader]);
  const multiScalarHost = join(directory, "multi_scalar_host.c");
  writeFileSync(
    multiScalarHost,
    [
      "#undef NDEBUG",
      "#include <assert.h>",
      "#include <stdint.h>",
      "extern int64_t tz_answer(void), tz_twice(int64_t), tz_wide_div(int64_t, int64_t);",
      "int main(void) {",
      "  assert(tz_twice(tz_answer()) == 84);",
      "  assert(tz_wide_div(1000000000000LL, 300000000000LL) == 3333333333333LL);",
      "  return 0;",
      "}",
      "",
    ].join("\n"),
  );
  const multiOwnedHost = join(directory, "multi_owned_host.c");
  writeFileSync(
    multiOwnedHost,
    [
      "#undef NDEBUG",
      "#include <assert.h>",
      "#include <stdio.h>",
      "#include <string.h>",
      '#include "multi_tag.h"',
      '#include "multi_pad.h"',
      "int main(void) {",
      "  tsuzuri_ubyte_buffer tag = {0, 0}, pad = {0, 0};",
      "  tz_make_tag(&tag, 3);",
      "  tz_make_pad(&pad, 2);",
      "  assert(tag.len == 3 && memcmp(tag.ptr, \"ABC\", 3) == 0);",
      "  assert(pad.len == 2 && memcmp(pad.ptr, \"ab\", 2) == 0);",
      "  fwrite(tag.ptr, 1, (size_t)tag.len, stdout);",
      "  fwrite(pad.ptr, 1, (size_t)pad.len, stdout);",
      "  tsuzuri_free(tag.ptr);",
      "  tsuzuri_free(pad.ptr);",
      "  return 0;",
      "}",
      "",
    ].join("\n"),
  );
  for (const optimization of ["-O0", "-O3"]) {
    const objA = join(directory, `multi-a${optimization}.obj`);
    const objB = join(directory, `multi-b${optimization}.obj`);
    cli(["build", library, "--no-cache", optimization, "--emit", "object", "-o", objA]);
    cli(["build", multiTwice, "--no-cache", optimization, "--emit", "object", "-o", objB]);
    assert.doesNotMatch(execute(nmTool, [objB]).stdout, /\.weak\.\S+\.default\./);
    for (const [label, linkFlags] of [["lld", nativeFlags], ["link", msvcLinkFlags]]) {
      const abExe = join(directory, `multi-ab-${label}${optimization}.exe`);
      execute(clang, [...linkFlags, optimization, multiScalarHost, objA, objB, "-o", abExe]);
      execute(abExe, []);
    }
    for (const [allocLabel, allocFlags] of [["system", []], ["small", ["--allocator", "small"]]]) {
      const objC = join(directory, `multi-c-${allocLabel}${optimization}.obj`);
      const objD = join(directory, `multi-d-${allocLabel}${optimization}.obj`);
      cli(["build", multiTag, "--no-cache", optimization, ...allocFlags, "--emit", "object", "-o", objC]);
      cli(["build", multiPad, "--no-cache", optimization, ...allocFlags, "--emit", "object", "-o", objD]);
      assert.doesNotMatch(execute(nmTool, [objC]).stdout, /\.weak\.\S+\.default\./);
      assert.doesNotMatch(execute(nmTool, [objD]).stdout, /\.weak\.\S+\.default\./);
      for (const [label, linkFlags] of [["lld", nativeFlags], ["link", msvcLinkFlags]]) {
        const cdExe = join(directory, `multi-cd-${allocLabel}-${label}${optimization}.exe`);
        execute(clang, [...linkFlags, optimization, "-I", directory, multiOwnedHost, objC, objD, "-o", cdExe]);
        assert.equal(execute(cdExe, []).stdout, "ABCab");
      }
      if (allocLabel === "system") {
        // Strong host definitions override the weak aliases even when multiple Tsuzuri objects are linked.
        const strongHost = join(directory, `multi_strong_host${optimization}.c`);
        writeFileSync(
          strongHost,
          [
            "#undef NDEBUG",
            "#include <assert.h>",
            "#include <stdio.h>",
            "#include <stdlib.h>",
            "#include <string.h>",
            '#include "multi_tag.h"',
            '#include "multi_pad.h"',
            "static int host_frees = 0;",
            "void tsuzuri_free(void *ptr) { host_frees++; free(ptr); }",
            "int main(void) {",
            "  tsuzuri_ubyte_buffer tag = {0, 0}, pad = {0, 0};",
            "  tz_make_tag(&tag, 3);",
            "  tz_make_pad(&pad, 2);",
            "  assert(tag.len == 3 && memcmp(tag.ptr, \"ABC\", 3) == 0);",
            "  assert(pad.len == 2 && memcmp(pad.ptr, \"ab\", 2) == 0);",
            "  tsuzuri_free(tag.ptr);",
            "  tsuzuri_free(pad.ptr);",
            "  assert(host_frees == 2);",
            "  fwrite(\"OK\", 1, 2, stdout);",
            "  return 0;",
            "}",
            "",
          ].join("\n"),
        );
        for (const [label, linkFlags] of [["lld", nativeFlags], ["link", msvcLinkFlags]]) {
          const strongExe = join(directory, `multi-strong-${label}${optimization}.exe`);
          execute(clang, [...linkFlags, optimization, "-I", directory, strongHost, objC, objD, "-o", strongExe]);
          assert.equal(execute(strongExe, []).stdout, "OK");
        }
      }
    }
  }
  console.log("Windows MSVC: multiple Tsuzuri objects linked with lld-link and link.exe at -O0 and -O3 (system and small allocators)");
  const wasm = join(directory, "answer.wasm");
  cli(["build", library, "--target", "wasm32", "-o", wasm]);
  const { module, instance } = await WebAssembly.instantiate(readFileSync(wasm));
  assert.deepEqual(WebAssembly.Module.imports(module), []);
  assert.equal(instance.exports.tz_answer(), 42n);
  // The machine's own target, named, builds, runs and tests like `--target native`.
  const suite = join(directory, "suite");
  mkdirSync(suite);
  writeFileSync(join(suite, "Main.tz"), 'test "passes" = assert true\ntest "adds" = assert (40 + 2 == 42)\n');
  const unused = { TSUZURI_RUNNER: "tsuzuri-runner-that-does-not-exist" };
  for (const optimization of ["-O0", "-O3"]) {
    for (const [example, output] of [["tzroutines", "21325334000\n"], ["control", "42\n"]]) {
      const executable = join(directory, `${example}-named${optimization}.exe`);
      cli(["build", `examples/${example}`, "--no-cache", optimization, "--target", named, "-o", executable]);
      assert.equal(execute(executable, []).stdout, output, `${example} ${optimization}`);
    }
    assert.equal(cli(["run", "examples/control", optimization, "--no-cache", "--target", named], true, unused).stdout, "42\n");
    assert.match(cli(["test", suite, optimization, "--target", named, "--json"], true, unused).stdout, /"passed":2,"failed":0/);
  }
  console.log(`Windows MSVC: the named target ${named} built, ran and tested at -O0 and -O3`);
  // A trap reports where it happened and ends the process with STATUS_ILLEGAL_INSTRUCTION (`llvm.trap`).
  const trapping = join(directory, "trap");
  mkdirSync(trapping);
  writeFileSync(join(trapping, "Main.tz"), "def divide :: i64 -> i64\nfn divide x = 10 / x\ndivide 0\n");
  for (const optimization of ["-O0", "-O3"]) {
    const trapped = diagnostic(cli(["run", trapping, optimization, "--json"], false));
    assert.equal(trapped.code, "E2005");
    assert.match(trapped.message, /exit code: 0xc000001d/);
    assert.match(trapped.message, /trap: integer division by zero at /);
    assert.equal(trapped.span.line, 2);
  }
  console.log("Windows MSVC: a trap reports its position and ends the process with 0xC000001D at -O0 and -O3");

  // W04: when standard error is missing, `--trap-info` and tzroutine runtime reports fall back to
  // OutputDebugStringW; when standard error is present, nothing is sent to the debugger.
  const launcher = join(directory, "windows_launch.exe");
  execute(clang, [...nativeFlags, "-O1", "tests/windows_launch.c", "-o", launcher]);
  const probeOut = join(directory, "probe.txt");
  const probeRun = execute(launcher, ["--no-handles", "--", launcher, "--probe", probeOut]);
  assert.match(probeRun.stdout.trim(), /^exit=0x00000000$/);
  const probeLines = readFileSync(probeOut, "utf8").trim().split(/\r?\n/);
  assert.equal(probeLines.length, 3);
  for (let fd = 0; fd < 3; fd++) {
    assert.match(probeLines[fd], new RegExp(`^fd${fd}=-2 handle${fd}=(?:0+|0x0+|\\(null\\))$`, "i"));
  }
  const probeDebug = join(directory, "probe-debug.txt");
  assert.match(execute(launcher, ["--no-handles", "--debug-strings", probeDebug, "--", launcher, "--probe-debug"]).stdout.trim(), /^exit=0x00000000$/);
  assert.deepEqual(readFileSync(probeDebug, "utf8").trimEnd().split("\n"), ["probe 1", "probe 2"]);

  const wgProject = join(directory, "wg-negative");
  mkdirSync(wgProject);
  writeFileSync(join(wgProject, "Main.tz"), "def main :: unit -> i32 = \\() ->\n    let group = WaitGroup.create ()\n    WaitGroup.done (ref group)\n    0\n");
  const jpDir = join(directory, "\u65e5\u672c\u8a9e");
  mkdirSync(jpDir);
  writeFileSync(join(jpDir, "Main.tz"), "def divide :: i64 -> i64\nfn divide x = 10 / x\ndivide 0\n");

  for (const optimization of ["-O0", "-O3"]) {
    const trapExe = join(directory, `trap-ods${optimization}.exe`);
    cli(["build", trapping, "--no-cache", optimization, "--trap-info", "-o", trapExe]);
    const odsTrap = join(directory, `ods-trap${optimization}.txt`);
    execute(launcher, ["--no-handles", "--debug-strings", odsTrap, "--", trapExe]);
    const trapLines = readFileSync(odsTrap, "utf8").trimEnd().split("\n");
    assert.equal(trapLines.length, 1, trapLines.join("\n"));
    assert.match(trapLines[0], /^trap: integer division by zero at .*Main\.tz:2:15$/);
    const trapExit = execute(launcher, ["--no-handles", "--", trapExe]);
    assert.match(trapExit.stdout.trim().split(/\r?\n/).pop(), /^exit=0xC000001D$/i);

    // With inherited standard error, the trap report goes to stderr and not to OutputDebugStringW.
    const odsInherited = join(directory, `ods-inherited${optimization}.txt`);
    const inherited = execute(launcher, ["--debug-strings", odsInherited, "--", trapExe]);
    assert.equal(readFileSync(odsInherited, "utf8"), "");
    assert.match(inherited.stderr, /trap: integer division by zero at /);

    const wgExe = join(directory, `wg-ods${optimization}.exe`);
    cli(["build", wgProject, "--no-cache", optimization, "-o", wgExe]);
    const odsWg = join(directory, `ods-wg${optimization}.txt`);
    execute(launcher, ["--no-handles", "--debug-strings", odsWg, "--", wgExe]);
    const wgLines = readFileSync(odsWg, "utf8").trimEnd().split("\n");
    assert.deepEqual(wgLines, ["Tsuzuri runtime: negative WaitGroup counter"]);

    const jpExe = join(directory, `jp-ods${optimization}.exe`);
    cli(["build", jpDir, "--no-cache", optimization, "--trap-info", "-o", jpExe]);
    const odsJp = join(directory, `ods-jp${optimization}.txt`);
    execute(launcher, ["--no-handles", "--debug-strings", odsJp, "--", jpExe]);
    const jpLines = readFileSync(odsJp, "utf8").trimEnd().split("\n");
    assert.equal(jpLines.length, 1);
    assert.ok(jpLines[0].includes("\u65e5\u672c\u8a9e"), jpLines[0]);
  }
  console.log("Windows MSVC: trap and runtime reports fall back to OutputDebugStringW without standard error at -O0 and -O3");

  // W42: 128-bit division, remainder, multiplication and shifts follow the Windows ABI at -O0 and -O3,
  // both inside Tsuzuri programs and in C hosts linked with a Tsuzuri object.
  const wideRun = join(directory, "i128-run");
  mkdirSync(wideRun);
  writeFileSync(join(wideRun, "Main.tz"), [
    "def main :: unit -> i32 = \\() ->",
    "    let! first_line = IO.gets ()",
    "    let! second_line = IO.gets ()",
    "    let first = Maybe.get first_line",
    "    let second = Maybe.get second_line",
    "    let a: i128 = Maybe.get (Parse.parse (ref first))",
    "    let b: i128 = Maybe.get (Parse.parse (ref second))",
    "    let ua: i128u = a as i128u",
    "    let ub: i128u = b as i128u",
    "    do! IO.puts $\"{a / b} {a % b} {ua / ub} {ua % ub}\"",
    "    0",
    "",
  ].join("\n"));
  const negUnsigned = BigInt.asUintN(128, -100n);
  const expectedNeg = `-14 -2 ${negUnsigned / 7n} ${negUnsigned % 7n}\n`;
  for (const optimization of ["-O0", "-O3"]) {
    assert.equal(cli(["run", wideRun, "--no-cache", optimization], true, {}, "100\n3\n").stdout, "33 1 33 1\n");
    assert.equal(cli(["run", wideRun, "--no-cache", optimization], true, {}, "-100\n7\n").stdout, expectedNeg);
  }

  const wideLib = join(directory, "i128-lib");
  mkdirSync(wideLib);
  writeFileSync(join(wideLib, "Main.tz"), [
    "export def sdiv :: i64 -> i64 -> i64 -> i64",
    "fn sdiv x scale y = (((x as i128) * (scale as i128)) / (y as i128)) as i64",
    "export def smod :: i64 -> i64 -> i64 -> i64",
    "fn smod x scale y = (((x as i128) * (scale as i128)) % (y as i128)) as i64",
    "export def udiv :: i64 -> i64 -> i64 -> i64",
    "fn udiv x scale y = ((((x as i64u) as i128u) * ((scale as i64u) as i128u)) / ((y as i64u) as i128u)) as i64",
    "export def umod :: i64 -> i64 -> i64 -> i64",
    "fn umod x scale y = ((((x as i64u) as i128u) * ((scale as i64u) as i128u)) % ((y as i64u) as i128u)) as i64",
    "",
  ].join("\n"));
  const wideHost = join(directory, "i128_host.c");
  writeFileSync(wideHost, [
    "#undef NDEBUG",
    "#include <assert.h>",
    "#include <stdint.h>",
    "#include <stdio.h>",
    "typedef unsigned __int128 u128;",
    "typedef __int128 s128;",
    "extern u128 __udivmodti4(u128 a, u128 b, u128 *rem);",
    "extern s128 __ashrti3(s128 a, int count);",
    "extern int64_t tz_sdiv(int64_t, int64_t, int64_t);",
    "extern int64_t tz_smod(int64_t, int64_t, int64_t);",
    "extern int64_t tz_udiv(int64_t, int64_t, int64_t);",
    "extern int64_t tz_umod(int64_t, int64_t, int64_t);",
    "static void put128(u128 v) { printf(\"%016llx%016llx \", (unsigned long long)(v >> 64), (unsigned long long)v); }",
    "static int check_exports(void) {",
    "  volatile s128 hundred = 100, three = 3;",
    "  assert(hundred / three == 33);",
    "  assert(tz_sdiv(100, 1, 3) == 33 && tz_smod(100, 1, 3) == 1);",
    "  assert(tz_sdiv(-100, 1, 7) == -14 && tz_smod(-100, 1, 7) == -2);",
    "  assert(tz_sdiv(1000000000000LL, 1000000000000LL, 1000000000000LL) == 1000000000000LL);",
    "  assert(tz_sdiv(-1000000000000LL, 1000000000000LL, 300000000000LL) == -3333333333333LL);",
    "  assert(tz_smod(-1000000000000LL, 1000000000000LL, 300000000000LL) == -100000000000LL);",
    "  assert(tz_udiv(1000000000000LL, 1000000000000LL, 700000LL) == 1428571428571428571LL);",
    "  assert(tz_umod(1000000000000LL, 1000000000000LL, 700000LL) == 300000LL);",
    "  return 0;",
    "}",
    "int main(void) {",
    "  check_exports();",
    "  unsigned long long al, ah, bl, bh; int shift;",
    "  while (scanf(\"%llx %llx %llx %llx %d\", &al, &ah, &bl, &bh, &shift) == 5) {",
    "    u128 a = ((u128)ah << 64) | (u128)al;",
    "    u128 b = ((u128)bh << 64) | (u128)bl;",
    "    s128 sa = (s128)a, sb = (s128)b;",
    "    u128 rem = 0;",
    "    u128 q = __udivmodti4(a, b, &rem);",
    "    u128 q_null = __udivmodti4(a, b, NULL);",
    "    put128(a * b); put128(a / b); put128(a % b);",
    "    put128((u128)(sa / sb)); put128((u128)(sa % sb));",
    "    put128(q); put128(rem); put128(q_null);",
    "    put128(a << shift); put128(a >> shift); put128((u128)__ashrti3(sa, shift));",
    "    putchar('\\n');",
    "  }",
    "  return 0;",
    "}",
    "",
  ].join("\n"));
  const mask128 = (1n << 128n) - 1n;
  const mask64 = (1n << 64n) - 1n;
  const hex128 = (v) => (v & mask128).toString(16).padStart(32, "0");
  const minSigned128 = -(1n << 127n);
  const pairs = [
    [0n, 1n, 0], [1n, 1n, 1], [mask128, 1n, 63],
    [mask128, mask128, 64], [1n << 127n, mask128, 65],
    [1n << 127n, 1n << 127n, 127], [mask64, mask64, 31],
    [BigInt.asUintN(128, -100n), 7n, 5],
    [BigInt.asUintN(128, 100n), BigInt.asUintN(128, -7n), 70],
    [BigInt.asUintN(128, -100n), BigInt.asUintN(128, -7n), 95],
  ];
  let seed = 42n;
  for (let index = 0; index < 100; index++) {
    seed = BigInt.asUintN(128, seed * 0x2360ed051fc65da44385df649fccf645n + 1n);
    const a = seed;
    seed = BigInt.asUintN(128, seed * 0x2360ed051fc65da44385df649fccf645n + 1n);
    let b = seed || 1n;
    if (BigInt.asIntN(128, a) === minSigned128 && BigInt.asIntN(128, b) === -1n) b = 1n;
    pairs.push([a, b, (index * 13) & 127]);
  }
  const stdinLines = pairs.map(([a, b, s]) =>
    `${(a & mask64).toString(16)} ${(a >> 64n).toString(16)} ${(b & mask64).toString(16)} ${(b >> 64n).toString(16)} ${s}`
  ).join("\n") + "\n";
  const expectedWide = pairs.map(([a, b, s]) => {
    const sa = BigInt.asIntN(128, a);
    const sb = BigInt.asIntN(128, b);
    const shift = BigInt(s);
    return [
      a * b, a / b, a % b,
      BigInt.asUintN(128, sa / sb), BigInt.asUintN(128, sa % sb),
      a / b, a % b, a / b,
      (a << shift) & mask128, a >> shift, BigInt.asUintN(128, sa >> shift),
    ].map(hex128).join(" ");
  });
  for (const optimization of ["-O0", "-O3"]) {
    const wideObj = join(directory, `i128${optimization}.obj`);
    cli(["build", wideLib, "--no-cache", optimization, "--emit", "object", "-o", wideObj]);
    const wideExe = join(directory, `i128${optimization}.exe`);
    execute(clang, [...nativeFlags, optimization, wideHost, wideObj, "-o", wideExe]);
    const lines = execute(wideExe, [], true, {}, stdinLines).stdout.replaceAll("\r\n", "\n").trimEnd().split("\n").map((line) => line.trim());
    assert.deepEqual(lines, expectedWide, `i128 reference mismatch at ${optimization}`);
  }
  console.log("Windows MSVC: 128-bit integer helpers match BigInt across -O0 and -O3");

  const copyHwnd = join(directory, "copy-hwnd");
  mkdirSync(copyHwnd);
  writeFileSync(join(copyHwnd, "Main.tz"), [
    "extern type copy Hwnd",
    "@trusted",
    'extern "GetDesktopWindow" def desktop :: unit -> Hwnd',
    "@trusted",
    'extern "IsWindow" def is_window :: Hwnd -> i32',
    "",
    "def main :: unit -> i32 = \\() ->",
    "    let h = desktop ()",
    "    let probe = \\() -> is_window h",
    "    let copied = h",
    "    probe () + is_window h + is_window copied - 2",
    "",
  ].join("\n"));
  for (const optimization of ["-O0", "-O3"]) {
    const hwndExe = join(directory, `copy-hwnd${optimization}.exe`);
    cli(["build", copyHwnd, "--no-cache", optimization, "-l", "user32", "-o", hwndExe]);
    assert.equal(execute(hwndExe, [], false).status, 1, `copy-hwnd ${optimization}`);
  }
  console.log("Windows MSVC: extern type copy Hwnd passed");

  const nullableWin = join(directory, "nullable-win");
  mkdirSync(nullableWin);
  writeFileSync(join(nullableWin, "Main.tz"), [
    "extern type Module",
    "extern type ModuleName",
    "extern type Slot",
    "@trusted",
    'extern "GetModuleHandleW" def module_handle :: Maybe<ModuleName> -> Maybe<Module>',
    "@trusted",
    'extern "TlsAlloc" def tls_alloc :: unit -> i32u',
    "@trusted",
    'extern "TlsGetValue" def tls_get :: i32u -> Maybe<Slot>',
    "def loaded :: Maybe<Module> -> i32 = \\m -> match m with | Some _ -> 1 | None -> 0",
    "def empty :: Maybe<Slot> -> i32 = \\s -> match s with | Some _ -> 0 | None -> 2",
    "def main :: unit -> i32 = \\() -> loaded (module_handle None) + empty (tls_get (tls_alloc ()))",
    "",
  ].join("\n"));
  for (const optimization of ["-O0", "-O3"]) {
    const nullExe = join(directory, `nullable-win${optimization}.exe`);
    cli(["build", nullableWin, "--no-cache", optimization, "-o", nullExe]);
    assert.equal(execute(nullExe, [], false).status, 3, `nullable-win ${optimization}`);
  }
  console.log("Windows MSVC: Maybe<H> NULL ABI passed");
  runUcrtArgumentsDifferential(compiler, clang, directory);

  // W21: @c_layout structs match real Win32 headers (LOGFONTW, DLGTEMPLATE, GUID, MSG, WNDCLASSEXW)
  // and CreateFontIndirectW succeeds with ref LogFont.
  const winCLayoutDir = join(directory, "win-c-layout");
  mkdirSync(winCLayoutDir);
  writeFileSync(join(winCLayoutDir, "Main.tz"), [
    "extern type copy Hwnd",
    "extern type copy Hinstance",
    "extern type copy Hicon",
    "extern type copy Hcursor",
    "extern type copy Hbrush",
    "extern type Hfont",
    "@c_layout",
    "record Point { x: i32, y: i32 }",
    "@c_layout",
    "record LogFont {",
    "    height: i32, width: i32, escapement: i32, orientation: i32, weight: i32,",
    "    italic: i8u, underline: i8u, strike_out: i8u, char_set: i8u,",
    "    out_precision: i8u, clip_precision: i8u, quality: i8u, pitch_and_family: i8u,",
    "    face_name: [i16u; 32]",
    "}",
    "@c_layout(pack = 2)",
    "record DlgTemplate { style: i32u, extended_style: i32u, cdit: i16u, x: i16, y: i16, cx: i16, cy: i16 }",
    "@c_layout",
    "record Guid { data1: i32u, data2: i16u, data3: i16u, data4: [i8u; 8] }",
    "@c_layout",
    "record Msg { hwnd: Maybe<Hwnd>, message: i32u, w_param: i64u, l_param: i64, time: i32u, pt: Point }",
    "@c_layout",
    "record WndClassEx {",
    "    cb_size: i32u, style: i32u, lpfn_wnd_proc: FnPtr<(Hwnd -> i32u -> i64u -> i64 -> i64)>,",
    "    cb_cls_extra: i32, cb_wnd_extra: i32, h_instance: Maybe<Hinstance>,",
    "    h_icon: Maybe<Hicon>, h_cursor: Maybe<Hcursor>, hbr_background: Maybe<Hbrush>,",
    "    lpsz_menu_name: Maybe<ref ZString>, lpsz_class_name: ref ZString, h_icon_sm: Maybe<Hicon>",
    "}",
    "@trusted",
    'extern "CreateFontIndirectW" def create_font :: ref LogFont -> Maybe<Hfont>',
    "@trusted",
    'extern "DeleteObject" def delete_object :: Hfont -> i32',
    "@trusted",
    'extern "RegisterClassExW" def register_class :: ref WndClassEx -> i16u',
    "export def dlg_items :: ref DlgTemplate -> i16u = \\d -> d.cdit",
    "export def guid_d1 :: ref Guid -> i32u = \\g -> g.data1",
    "export def msg_code :: ref Msg -> i32u = \\m -> m.message",
    "def main :: unit -> i32 = \\() ->",
    "    let lf = LogFont {",
    "        height: -12i32, width: 0i32, escapement: 0i32, orientation: 0i32, weight: 400i32,",
    "        italic: 0i8u, underline: 0i8u, strike_out: 0i8u, char_set: 1i8u,",
    "        out_precision: 0i8u, clip_precision: 0i8u, quality: 0i8u, pitch_and_family: 0i8u,",
    "        face_name: FixedArray.init (\\_ -> 0i16u)",
    "    }",
    "    match create_font (ref lf) with",
    "    | Maybe.Some f -> if delete_object f != 0i32 then 7i32 else 1i32",
    "    | Maybe.None -> 2i32",
    "",
  ].join("\n"));
  const winCLayoutH = join(directory, "win_c_layout.h");
  cli(["build", winCLayoutDir, "--emit", "header", "-o", winCLayoutH]);
  const winCLayoutCheck = join(directory, "win_c_layout_check.c");
  writeFileSync(winCLayoutCheck, [
    "#define WIN32_LEAN_AND_MEAN",
    "#include <windows.h>",
    "#include <stddef.h>",
    '#include "win_c_layout.h"',
    '_Static_assert(sizeof(tz_record_4Main_7LogFont) == sizeof(LOGFONTW), "LOGFONTW size");',
    '_Static_assert(offsetof(tz_record_4Main_7LogFont, face_name) == offsetof(LOGFONTW, lfFaceName), "LOGFONTW face");',
    '_Static_assert(sizeof(tz_record_4Main_11DlgTemplate) == sizeof(DLGTEMPLATE), "DLGTEMPLATE size");',
    '_Static_assert(offsetof(tz_record_4Main_11DlgTemplate, cdit) == offsetof(DLGTEMPLATE, cdit), "DLGTEMPLATE cdit");',
    '_Static_assert(sizeof(tz_record_4Main_4Guid) == sizeof(GUID), "GUID size");',
    '_Static_assert(sizeof(tz_record_4Main_3Msg) == sizeof(MSG), "MSG size");',
    '_Static_assert(sizeof(tz_record_4Main_10WndClassEx) == sizeof(WNDCLASSEXW), "WNDCLASSEXW size");',
    '_Static_assert(offsetof(tz_record_4Main_10WndClassEx, lpsz_class_name) == offsetof(WNDCLASSEXW, lpszClassName), "WNDCLASSEXW class");',
    "int ok(void) { return 0; }",
    "",
  ].join("\n"));
  execute(clang, [...nativeFlags, "-c", "-I", directory, winCLayoutCheck, "-o", join(directory, "win_c_layout_check.obj")]);
  const fontExe = join(directory, "win-c-layout-font.exe");
  cli(["build", winCLayoutDir, "--no-cache", "-O3", "-l", "gdi32", "-l", "user32", "-o", fontExe]);
  assert.equal(execute(fontExe, [], false).status, 7, "CreateFontIndirectW with @c_layout LogFont");
  console.log("Windows MSVC: W21 @c_layout Win32 header parity & CreateFontIndirectW passed");

  // W36: a @c_layout record without ref is the C struct by value. PtInRect(const RECT *, POINT) takes
  // the POINT in one integer register on x64 and Arm64; a pointer there reads another point.
  const byValueWin = join(directory, "by-value-win");
  mkdirSync(byValueWin);
  writeFileSync(join(byValueWin, "Main.tz"), [
    "@c_layout",
    "record Rect { left: i32, top: i32, right: i32, bottom: i32 }",
    "@c_layout",
    "record Point { x: i32, y: i32 }",
    "@trusted",
    'extern "PtInRect" def pt_in_rect :: ref Rect -> Point -> i32',
    "def main :: unit -> i32 = \\() ->",
    "    let r = Rect { left: 0i32, top: 0i32, right: 10i32, bottom: 10i32 }",
    "    let inside = pt_in_rect (ref r) (Point { x: 5i32, y: 5i32 })",
    "    let outside = pt_in_rect (ref r) (Point { x: 5i32, y: 50i32 })",
    "    inside + outside * 10i32",
    "",
  ].join("\n"));
  const byValueIr = join(directory, "by-value-win.ll");
  cli(["build", byValueWin, "--no-cache", "--emit", "llvm", "-o", byValueIr]);
  assert.match(readFileSync(byValueIr, "utf8"), /^declare (?:dllimport )?i32 @PtInRect\(ptr, i64\)$/m, "PtInRect takes the POINT by value");
  for (const optimization of ["-O0", "-O3"]) {
    const byValueExe = join(directory, `by-value-win${optimization}.exe`);
    cli(["build", byValueWin, "--no-cache", optimization, "-l", "user32", "-o", byValueExe]);
    assert.equal(execute(byValueExe, [], false).status, 1, `PtInRect with a by-value POINT ${optimization}`);
  }
  console.log("Windows MSVC: W36 @c_layout by value (PtInRect) passed");

  // W24 + NS07: extern view with ExternAddr live HeapAlloc / HeapFree round-trip, zero rejection, and misaligned trap site.
  const winViewDir = join(directory, "win-extern-view");
  mkdirSync(winViewDir);
  writeFileSync(join(winViewDir, "Main.tz"), [
    "record Point { x: i32, y: i32 }",
    "@trusted",
    'extern "GetProcessHeap" def process_heap :: unit -> i64',
    "@trusted",
    'extern "HeapAlloc" def heap_alloc :: i64 -> i32u -> i64 -> i64',
    "@trusted",
    'extern "HeapFree" def heap_free :: i64 -> i32u -> i64 -> i32',
    "@trusted",
    "extern view def read_point :: ExternAddr -> Point",
    "@trusted",
    "extern view def write_point :: ExternAddr -> ref Point -> unit",
    "def main :: Array<string> -> i32 = \\args ->",
    "    if args.length > 0 then",
    "        let bad = Maybe.get (ExternAddr.of_i64 2)",
    "        (read_point bad).x",
    "    else",
    "        let zero_none = match ExternAddr.of_i64 0 with | Maybe.None -> 0i32 | Maybe.Some _ -> 99i32",
    "        let heap = process_heap ()",
    "        let raw = heap_alloc heap 8i32u 8",
    "        let address = Maybe.get (ExternAddr.of_i64 raw)",
    "        let point = Point { x: 40i32, y: 2i32 }",
    "        write_point address (ref point)",
    "        let back = read_point address",
    "        let _ = heap_free heap 0i32u raw",
    "        back.x + back.y + zero_none",
    "",
  ].join("\n"));
  for (const optimization of ["-O0", "-O3"]) {
    const viewExe = join(directory, `win-view${optimization}.exe`);
    cli(["build", winViewDir, "--no-cache", optimization, "--trap-info", "-o", viewExe]);
    assert.equal(execute(viewExe, [], false).status, 42, `extern view HeapAlloc ${optimization}`);
    const trapped = execute(viewExe, ["misaligned"], false);
    assert.equal(trapped.status >>> 0, 0xc000001d, `extern view misaligned trap ${optimization}`);
    assert.match(trapped.stderr, /index out of bounds at .*Main\.tz:15:/, `extern view trap site ${optimization}: ${trapped.stderr}`);
  }
  console.log("Windows MSVC: W24/NS07 extern view ExternAddr HeapAlloc round-trip & trap passed");

  // W17: `@link("gdi32")` links GdiFlush without `-l gdi32` and emits `declare dllimport`.
  const w17WinDir = join(directory, "win-w17-link");
  mkdirSync(w17WinDir);
  writeFileSync(join(w17WinDir, "Main.tz"), [
    '@trusted @link("gdi32")',
    'extern "GdiFlush" def gdi_flush :: unit -> bool',
    "def main :: unit -> i32 = \\() ->",
    "    if gdi_flush () then 7i32 else 8i32",
    "",
  ].join("\n"));
  const w17Ir = join(directory, "win-w17.ll");
  cli(["build", w17WinDir, "--no-cache", "--emit", "llvm", "-o", w17Ir]);
  assert.match(readFileSync(w17Ir, "utf8"), /declare dllimport i32 @GdiFlush\(\)/);
  for (const optimization of ["-O0", "-O3"]) {
    const w17Exe = join(directory, `win-w17${optimization}.exe`);
    cli(["build", w17WinDir, "--no-cache", optimization, "-o", w17Exe]);
    assert.equal(execute(w17Exe, [], false).status, 7, `W17 @link("gdi32") ${optimization}`);
  }
  console.log("Windows MSVC: W17 @link(\"gdi32\") and dllimport passed");

  // W05: `--emit shared` writes `<name>.dll` and `<name>.lib`, exports only `shared_exports`, caches
  // DLL + import library + PDB, and runs from C hosts (including tzroutine + host threads and OS APIs).
  const llvmReadobjCandidate = join(dirname(clang), "llvm-readobj.exe");
  const readobjTool = existsSync(llvmReadobjCandidate) ? llvmReadobjCandidate : "llvm-readobj";
  const coffExports = (dllPath) =>
    execute(readobjTool, ["--coff-exports", dllPath])
      .stdout.split(/\r?\n/)
      .map((line) => /^\s*Name:\s*(\S+)\s*$/.exec(line)?.[1])
      .filter(Boolean)
      .sort();
  const sharedDir = join(directory, "w05-shared");
  const sharedCache = join(directory, "w05-cache");
  mkdirSync(sharedDir);
  const tagSrc = join(sharedDir, "tag-src");
  mkdirSync(tagSrc);
  writeFileSync(
    join(tagSrc, "Main.tz"),
    [
      "export def add :: i64 -> i64 -> i64",
      "fn add a b = a + b",
      "export def make_tag :: i64 -> [ubyte]",
      "fn make_tag n = Array.init n (\\i -> (65 + i) as ubyte)",
      "",
    ].join("\n"),
  );
  const tagDllHeader = join(sharedDir, "tag.h");
  cli(["build", tagSrc, "--emit", "header", "-o", tagDllHeader]);
  const tagDllHost = join(sharedDir, "tag_host.c");
  writeFileSync(
    tagDllHost,
    [
      "#undef NDEBUG",
      "#include <assert.h>",
      "#include <stdio.h>",
      "#include <string.h>",
      '#include "tag.h"',
      "int main(void) {",
      "  assert(tz_add(40, 2) == 42);",
      "  tsuzuri_ubyte_buffer tag = {0, 0};",
      "  tz_make_tag(&tag, 3);",
      "  assert(tag.len == 3 && memcmp(tag.ptr, \"ABC\", 3) == 0);",
      "  fwrite(tag.ptr, 1, 3, stdout);",
      "  tsuzuri_free(tag.ptr);",
      "  return 0;",
      "}",
      "",
    ].join("\n"),
  );
  for (const optimization of ["-O0", "-O3"]) {
    const outSub = join(sharedDir, `out${optimization}`);
    mkdirSync(outSub);
    const dllPath = join(outSub, "my tag.dll");
    const libPath = join(outSub, "my tag.lib");
    cli(["build", tagSrc, "--no-cache", optimization, "--emit", "shared", "-o", dllPath]);
    assert.deepEqual(readdirSync(outSub).sort(), ["my tag.dll", "my tag.lib"]);
    assert.deepEqual(coffExports(dllPath), ["tsuzuri_alloc", "tsuzuri_free", "tz_add", "tz_make_tag"]);
    const nmOut = execute(nmTool, [libPath]).stdout;
    assert.doesNotMatch(nmOut, /\.weak\./);
    for (const sym of ["__imp_tsuzuri_alloc", "__imp_tsuzuri_free", "__imp_tz_add", "__imp_tz_make_tag"]) {
      assert.match(nmOut, new RegExp(`\\b${sym}\\b`));
    }
    const readobjLib = execute(readobjTool, [libPath]).stdout;
    assert.match(readobjLib, /File:\s*my tag\.dll\r?\nFormat:\s*COFF-import-file-/);

    const countingDll = join(outSub, "counting.dll");
    cli(["build", tagSrc, "--no-cache", optimization, "--allocator", "counting", "--emit", "shared", "-o", countingDll]);
    assert.deepEqual(coffExports(countingDll), ["tsuzuri_alloc", "tsuzuri_alloc_stats", "tsuzuri_free", "tz_add", "tz_make_tag"]);

    for (const [label, linkFlags] of [["lld", nativeFlags], ["link", msvcLinkFlags]]) {
      const hostExe = join(outSub, `host-${label}.exe`);
      execute(clang, [...linkFlags, optimization, "-I", sharedDir, tagDllHost, libPath, "-o", hostExe]);
      assert.equal(execute(hostExe, []).stdout, "ABC");
    }

    // Runtime-embedded DLL: tzroutine scheduler + 8 host OS threads (verifies TLS detach cleanup).
    const tzDll = join(outSub, "tz_rt.dll");
    const tzLib = join(outSub, "tz_rt.lib");
    cli(["build", "tests/fixtures/tzroutine/Main.tz", "--no-cache", optimization, "--emit", "shared", "-o", tzDll]);
    const tzDllHost = join(outSub, "tz_dll_host.c");
    writeFileSync(
      tzDllHost,
      [
        "#undef NDEBUG",
        "#include <assert.h>",
        "#include <process.h>",
        "#include <stdint.h>",
        "#include <windows.h>",
        "extern int64_t tz_sum_atomic(int64_t), tz_nested(int64_t), tz_moves_owned(void), tz_go_owned(void), tz_counts(void);",
        "static unsigned __stdcall worker(void *arg) {",
        "  (void)arg;",
        "  assert(tz_sum_atomic(100) == 4950);",
        "  return 0;",
        "}",
        "int main(void) {",
        "  assert(tz_sum_atomic(100) == 4950);",
        "  assert(tz_nested(10) == 2047);",
        "  assert(tz_moves_owned() == 13);",
        "  assert(tz_go_owned() == 11);",
        "  assert(tz_counts() == 1);",
        "  HANDLE threads[8];",
        "  for (int i = 0; i < 8; i++) {",
        "    uintptr_t h = _beginthreadex(NULL, 0, worker, NULL, 0, NULL);",
        "    assert(h != 0);",
        "    threads[i] = (HANDLE)h;",
        "  }",
        "  assert(WaitForMultipleObjects(8, threads, TRUE, 30000) == WAIT_OBJECT_0);",
        "  for (int i = 0; i < 8; i++) CloseHandle(threads[i]);",
        "  return 0;",
        "}",
        "",
      ].join("\n"),
    );
    const tzHostExe = join(outSub, "tz_dll_host.exe");
    execute(clang, [...nativeFlags, optimization, tzDllHost, tzLib, "-o", tzHostExe]);
    execute(tzHostExe, []);
  }

  // Debug PDB + build cache round-trip for DLL + import library + PDB.
  const debugSub = join(sharedDir, "debug");
  mkdirSync(debugSub);
  const debugDll = join(debugSub, "tag_dbg.dll");
  const debugLib = join(debugSub, "tag_dbg.lib");
  const debugPdb = join(debugSub, "tag_dbg.pdb");
  cli(["build", tagSrc, "-g", "--emit", "shared", "-o", debugDll], true, { TSUZURI_CACHE_DIR: sharedCache });
  assert.ok(existsSync(debugPdb), "MSVC debug DLL must write adjacent .pdb");
  assert.match(execute(readobjTool, ["--coff-debug-directory", debugDll]).stdout, /PDBFileName:\s*tag_dbg\.pdb/);
  const firstDllBytes = readFileSync(debugDll);
  const firstLibBytes = readFileSync(debugLib);
  const firstPdbBytes = readFileSync(debugPdb);
  rmSync(debugSub, { recursive: true, force: true });
  mkdirSync(debugSub);
  cli(["build", tagSrc, "-g", "--emit", "shared", "-o", debugDll], true, { TSUZURI_CACHE_DIR: sharedCache });
  assert.deepEqual(readFileSync(debugDll), firstDllBytes);
  assert.deepEqual(readFileSync(debugLib), firstLibBytes);
  assert.deepEqual(readFileSync(debugPdb), firstPdbBytes);

  // W35: `--emit shared --trap-mode return` exports `tsuzuri_try_*` alongside `tz_*` and catches traps cleanly.
  const trapDllSrc = join(sharedDir, "trap-dll-src");
  mkdirSync(trapDllSrc);
  writeFileSync(join(trapDllSrc, "Main.tz"), "export def safe_div :: own i64 -> own i64 -> i64\nfn safe_div a b = a / b\n");
  const trapDllHdr = join(sharedDir, "trap_dll.h");
  cli(["build", trapDllSrc, "--emit", "header", "--trap-mode", "return", "-o", trapDllHdr]);
  const trapDllPath = join(sharedDir, "trap_dll.dll");
  cli(["build", trapDllSrc, "-O3", "--no-cache", "--emit", "shared", "--trap-mode", "return", "-o", trapDllPath]);
  assert.ok(existsSync(`${trapDllPath}.trap.json`));
  const trapDllHostC = join(sharedDir, "trap_dll_host.c");
  writeFileSync(trapDllHostC, [
    "#undef NDEBUG",
    "#include <assert.h>",
    "#include <stdint.h>",
    '#include "trap_dll.h"',
    "int main(void) {",
    "  tsuzuri_trap_info trap = {0, 0}; int64_t out = -1;",
    "  assert(tsuzuri_try_safe_div(&trap, &out, 42, 6) == 0 && out == 7);",
    "  assert(tsuzuri_try_safe_div(&trap, &out, 42, 0) == 1 && trap.site != 0 && trap.kind == 1);",
    "  assert(tsuzuri_try_safe_div(&trap, &out, 9, 3) == 0 && out == 3);",
    "  return 0;",
    "}",
    "",
  ].join("\n"));
  const trapDllHostExe = join(sharedDir, "trap_dll_host.exe");
  execute(clang, [...cCompileFlags(clang), "-O2", "-I", sharedDir, trapDllHostC, join(sharedDir, "trap_dll.lib"), "-o", trapDllHostExe]);
  execute(trapDllHostExe, []);

  // Refusals: non-.dll extension, --allocator host, and unresolved extern.
  const badExt = diagnostic(cli(["build", tagSrc, "--emit", "shared", "-o", join(sharedDir, "bad.so"), "--json"], false));
  assert.equal(badExt.code, "E2000");
  assert.match(badExt.message, /must end with '\.dll'/);
  const badHost = diagnostic(cli(["build", tagSrc, "--emit", "shared", "--allocator", "host", "-o", join(sharedDir, "bad_host.dll"), "--json"], false));
  assert.equal(badHost.code, "E2000");
  const unresolvedLib = join(sharedDir, "unresolved");
  mkdirSync(unresolvedLib);
  writeFileSync(join(unresolvedLib, "Main.tz"), "extern def missing_host :: unit -> i64\nexport def call_missing :: i64\nfn call_missing = missing_host ()\n");
  const unresolvedErr = diagnostic(cli(["build", unresolvedLib, "--no-cache", "--emit", "shared", "-o", join(sharedDir, "unresolved.dll"), "--json"], false));
  assert.equal(unresolvedErr.code, "E2002");
  assert.match(unresolvedErr.message, /unresolved symbols: tsuzuri_host_Main_missing_host/);
  assert.doesNotMatch(unresolvedErr.message, /shared libraries require the Clang linker/);
  const unresolvedExeDir = join(sharedDir, "unresolved-exe");
  mkdirSync(unresolvedExeDir);
  writeFileSync(join(unresolvedExeDir, "Main.tz"), "extern def host_value :: unit -> i64\ndef main :: unit -> i32 = \\() -> (host_value ()) as i32\n");
  const unresolvedExeErr = diagnostic(cli(["build", unresolvedExeDir, "--no-cache", "-o", join(sharedDir, "unresolved.exe"), "--json"], false));
  assert.equal(unresolvedExeErr.code, "E2002");
  assert.match(unresolvedExeErr.message, /unresolved symbols: tsuzuri_host_Main_host_value/);
  assert.doesNotMatch(unresolvedExeErr.message, /install LLVM\/Clang/);
  console.log("Windows MSVC: W05 --emit shared (.dll + .lib + .pdb + cache + tzroutine threads) passed");

  // F21: `@cpu` multiversioning (SSE4.2+POPCNT / AVX2+BMI1+BMI2+LZCNT / AVX-512) and runtime
  // CPUID/XGETBV dispatch on Windows x64 match portable/WASM output across -O0 and -O3.
  const winCpuDir = join(directory, "win-cpu-dispatch");
  mkdirSync(winCpuDir);
  writeFileSync(join(winCpuDir, "Main.tz"), [
    '@cpu ["sse4.2", "avx2", "avx512"]',
    "export def bit_mix :: i64u -> i64u -> i64u",
    "fn bit_mix bitbuf n =",
    "    let bits = n & 63i64u",
    "    let masked = bitbuf & ((1i64u <<< bits) - 1i64u)",
    "    let shifted = bitbuf >>> bits",
    "    let tz = (Int.trailing_zeros bitbuf) as i64u",
    "    let lz = (Int.leading_zeros bitbuf) as i64u",
    "    let pop = (Int.count_ones bitbuf) as i64u",
    "    let a: i32x8 = Simd.splat ((masked & 0xFFFFi64u) as i32)",
    "    let b: i32x8 = Simd.splat ((shifted & 0xFFFFi64u) as i32)",
    "    let lane_sum = (Simd.sum_lanes (a + b)) as i64u",
    "    masked ^ shifted ^ (tz * 131i64u) ^ (lz * 257i64u) ^ (pop * 521i64u) ^ lane_sum",
    "",
    "export def check_all :: i64",
    "fn check_all =",
    "    let mut acc = 0i64u",
    "    let mut state = 0x9E3779B97F4A7C15i64u",
    "    for i in 0 .. 63 do",
    "        let v = if i == 0 then 0i64u elif i == 1 then 1i64u else state",
    "        acc = (acc * 1000003i64u) ^ (bit_mix v (i as i64u))",
    "        state = state * 6364136223846793005i64u + 1442695040888963407i64u",
    "    acc as i64",
    "",
    "check_all()",
    "",
  ].join("\n"));
  const winCpuWasm = join(directory, "win-cpu.wasm");
  cli(["build", winCpuDir, "--target", "wasm32", "-O3", "--no-cache", "-o", winCpuWasm]);
  const winCpuExpected = String(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(winCpuWasm))).exports.tz_check_all());
  for (const optimization of ["-O0", "-O3"]) {
    const winCpuExe = join(directory, `win-cpu${optimization}.exe`);
    cli(["build", winCpuDir, "--no-cache", optimization, "-o", winCpuExe]);
    assert.equal(execute(winCpuExe, []).stdout.trim(), winCpuExpected, `F21 Windows default ${optimization}`);
    assert.equal(execute(winCpuExe, [], true, { TSUZURI_CPU_FORCE: "baseline" }).stdout.trim(), winCpuExpected, `F21 Windows baseline ${optimization}`);
    if (process.arch === "x64") {
      for (const variant of ["sse4.2", "avx2", "avx512"]) {
        const res = execute(winCpuExe, [], false, { TSUZURI_CPU_FORCE: variant });
        if (res.status === 0) assert.equal(res.stdout.trim(), winCpuExpected, `F21 Windows ${variant} ${optimization}`);
        else assert.match(res.stderr, /requested variant is unavailable or unknown/, `F21 Windows ${variant} ${optimization}`);
      }
      const badVariant = execute(winCpuExe, [], false, { TSUZURI_CPU_FORCE: "sve" });
      assert.notEqual(badVariant.status, 0, `F21 Windows sve must fail ${optimization}`);
      assert.match(badVariant.stderr, /requested variant is unavailable or unknown/);
    }
  }
  const winCpuRtExe = join(directory, "win-cpu-runtime.exe");
  execute(clang, [...cCompileFlags(clang), "-O3", join(repository, "tests/cpu_runtime.c"), "-o", winCpuRtExe]);
  const winCpuRtOut = execute(winCpuRtExe, []).stdout.trim();
  const winCpuMatch = winCpuRtOut.match(/^features=(\d+) variant=(\d+)$/);
  assert.ok(winCpuMatch, `unexpected cpu_runtime output: ${winCpuRtOut}`);
  if (process.arch === "x64") {
    assert.ok((Number(winCpuMatch[1]) & 1) !== 0, `Windows x64 must detect SSE4.2+POPCNT: ${winCpuRtOut}`);
  }
  console.log(`Windows MSVC: F21 @cpu multiversioning & CPUID dispatch passed (${winCpuRtOut})`);

  // GD29: user `@link("kernel32")` declarations matching runtime Win32 names (`GetStdHandle`,
  // `WriteFile`) must not collide with runtime `declare` lines and must keep trap reporting working.
  const gd29Dir = join(directory, "gd29-win32-extern");
  mkdirSync(gd29Dir, { recursive: true });
  writeFileSync(join(gd29Dir, "Main.tz"), [
    '@link("kernel32")',
    'extern "GetStdHandle" def get_std_handle :: i32 -> i64',
    '@link("kernel32")',
    '@count(2, none)',
    'extern "WriteFile" def write_file :: i64 -> ref [ubyte] -> i32u -> ref mut i32u -> i64 -> i32',
    "def main :: Array<string> -> i32 = \\args ->",
    "    let handle = get_std_handle (-11i32)",
    "    let bytes: [ubyte] = [104i8u, 101i8u, 108i8u, 108i8u, 111i8u, 10i8u]",
    "    let mut written: i32u = 0i32u",
    "    let _ = write_file handle (ref bytes) 6i32u (ref mut written) 0",
    "    if args.length > 0 && args[0] == \"trap\" then 1 / 0 else 0",
    "",
  ].join("\n"));
  for (const optimization of ["-O0", "-O3"]) {
    const gd29Exe = join(directory, `gd29${optimization}.exe`);
    cli(["build", gd29Dir, "--no-cache", optimization, "--trap-info", "-o", gd29Exe]);
    assert.equal(execute(gd29Exe, []).stdout, "hello\n", `GD29 stdout ${optimization}`);
    const trapped = execute(gd29Exe, ["trap"], false);
    assert.notEqual(trapped.status, 0, `GD29 trap status ${optimization}`);
    assert.match(trapped.stderr, /integer division by zero/, `GD29 trap stderr ${optimization}: ${trapped.stderr}`);
  }
  console.log("Windows MSVC: GD29 user @link Win32 declarations passed");

  runGuiStage(compiler, clang, directory);
  console.log("Windows MSVC: native O0/O3, tzroutines and Parallel, linked IR, UTF-8, hardlinks, atomic replacement, object ABI and WASM passed");
    }
  } finally {
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
  }
}
