// F10, TZ12: Mutex.with_lock and channels under `--trap-mode return`. A trap inside the lock is caught by the boundary
// of the call, which releases the locks that the thread holds (src/runtime/trap.c calls the hook that
// src/runtime/tzroutine.c installs), so the next call locks again, and a Parallel whose item traps inside
// the lock (inside the boundary Parallel runs every item on the calling thread) leaves no lock held. A wait on a
// channel that nothing can end is a deadlock, which the verdict turns into a trap of the call, and the thread is
// clean afterwards. Native objects embed the runtime; hosts that link the LLVM output provide trap.c themselves and
// link the scheduler, here with one, two and eight Ps. Usage: node tests/trap_return_sync.mjs [path/to/tsuzuri]
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const isWindows = process.platform === "win32";
const exeExt = isWindows ? ".exe" : "";
const compiler = resolve(process.argv[2] ?? `target/release/tsuzuri${exeExt}`);
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isBundledClang = /tsuzuri-clang(?:\.exe)?$/i.test(clang);
const hostCFlags = isWindows
  ? (isBundledClang
      ? ["-D_CRT_SECURE_NO_WARNINGS"]
      : [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"])
  : ["-pthread"];
const tzroutineLibs = isWindows ? ["-lws2_32"] : [];
const fixture = join(repository, "tests/fixtures/trap_return_sync");
const root = mkdtempSync(join(tmpdir(), "tsuzuri-trap-return-sync-"));
const sanitizer = !isWindows && process.env.TSUZURI_TSAN === "1"
  ? ["-fsanitize=thread"]
  : !isWindows && process.env.TSUZURI_ASAN === "1"
    ? ["-fsanitize=address"]
    : [];
// TSUZURI_SYNC_ROUNDS raises the number of calls for a stress run.
const rounds = Number(process.env.TSUZURI_SYNC_ROUNDS ?? 300);

function execute(program, args, success = true, environment = {}) {
  const result = spawnSync(program, args, {
    cwd: repository, encoding: "utf8", timeout: 300_000, maxBuffer: 8 * 1024 * 1024, env: { ...process.env, ...environment },
  });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const build = (flags, output, success = true) => execute(compiler, ["build", fixture, ...flags, "-o", output], success);

try {
  const headers = join(root, "include");
  mkdirSync(headers);
  build(["--emit", "header", "--trap-mode", "return"], join(headers, "trap_return_sync.h"));
  for (const optimization of ["-O0", "-O3"]) {
    if (isWindows) {
      // On Windows, an object that embeds tzroutine stays E2002; shared DLL and linked IR carry it.
      const badObj = build(["--emit", "object", "--trap-mode", "return", optimization], join(root, `sync${optimization}.obj`), false);
      assert.equal(badObj.status, 1);
      assert.match(badObj.stderr, /E2002.*Windows COFF objects with embedded tzroutine/s);

      const dllDir = join(root, `dll${optimization}`);
      mkdirSync(dllDir);
      const dllPath = join(dllDir, "trap_return_sync.dll");
      build(["--emit", "shared", "--trap-mode", "return", optimization, "--no-cache"], dllPath);
      const dllHost = join(dllDir, `host${optimization}${exeExt}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", ...hostCFlags, `-I${headers}`,
        "tests/trap_return_sync_host.c", join(dllDir, "trap_return_sync.lib"), "-o", dllHost]);
      assert.match(execute(dllHost, [String(rounds)]).stdout, new RegExp(`^ok ${rounds}\\r?\\n$`), `shared DLL ${optimization}`);
    } else {
      const object = join(root, `sync${optimization}.o`);
      build(["--emit", "object", "--trap-mode", "return", optimization], object);
      const host = join(root, `host${optimization}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", "-pthread", ...sanitizer, `-I${headers}`, "tests/trap_return_sync_host.c", object, "-o", host]);
      assert.match(execute(host, [String(rounds)]).stdout, new RegExp(`^ok ${rounds}\\n$`), `object ${optimization}`);
      // The same host over a counting allocator: no block outlives a call, trapped or not. The embedded
      // runtime of the object is not instrumented, so a sanitizer would miss its atomics and report races
      // that its synchronization excludes; the linked builds below run the sanitizer over every line of C.
      const counted = join(root, `counted${optimization}`);
      execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1", "-pthread", "-DCOUNTING", `-I${headers}`, "tests/trap_return_sync_host.c", object, "-o", counted]);
      assert.match(execute(counted, [String(rounds)]).stdout, new RegExp(`^ok ${rounds}\\n$`), `counted object ${optimization}`);
    }

    // The host of LLVM IR: the trap runtime in the host, and the tzroutine scheduler, which Mutex, Parallel and
    // DataChannel use natively (TZ12, W35), at one, two and eight Ps.
    const ir = join(root, `sync${optimization}.ll`);
    build(["--emit", "llvm", "--trap-mode", "return", optimization], ir);
    const text = readFileSync(ir, "utf8");
    for (const declaration of ["declare i32 @tsuzuri_tz_mutex32_lock(ptr)", "declare i32 @tsuzuri_tz_parallel(ptr, ptr, i64)", "declare i32 @tsuzuri_channel_send(ptr, ptr)"]) {
      assert.ok(text.includes(`${declaration}\n`), `${optimization}: ${declaration}`);
    }
    const linked = join(root, `linked${optimization}${exeExt}`);
    if (isWindows) {
      const hostObj = join(root, `sync-host${optimization}.obj`);
      const tzrObj = join(root, `sync-tzr${optimization}.obj`);
      execute(clang, ["-std=c11", "-c", optimization, ...hostCFlags, "-DLINKED", `-I${headers}`, "tests/trap_return_sync_host.c", "-o", hostObj]);
      execute(clang, ["-std=c11", "-c", optimization, ...hostCFlags, "src/runtime/tzroutine.c", "-o", tzrObj]);
      execute(clang, [optimization, "-Wno-override-module", ...hostCFlags, hostObj, tzrObj, ir, ...tzroutineLibs, "-o", linked]);
    } else {
      execute(clang, ["-std=c11", optimization, "-Wno-override-module", "-pthread", ...sanitizer, "-DLINKED", `-I${headers}`,
        "tests/trap_return_sync_host.c", ir, "-x", "c", "src/runtime/tzroutine.c", "-o", linked]);
    }
    for (const processors of [1, 2, 8]) {
      const run = execute(linked, [String(rounds)], true, { TSUZURI_MAXPROCS: String(processors) });
      assert.match(run.stdout, new RegExp(`^ok ${rounds}\\r?\\n$`), `linked ${optimization} with ${processors} Ps`);
    }
  }
  console.log("trap_return_sync: a trap inside Mutex.with_lock releases the lock, and a deadlock or a trap in a channel program is a trap of the call (object and linked IR, 1, 2 and 8 Ps, -O0 and -O3)");
} finally {
  rmSync(root, { recursive: true, force: true });
}
