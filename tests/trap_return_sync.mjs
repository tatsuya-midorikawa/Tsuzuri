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

  // GB36: a trap caught by tsuzuri_try_<name> called from an extern host function must restore
  // the caller thread's locks (only releasing locks taken inside the boundary), scopes, locks to M,
  // syscall depth, and pseudo-G outside/running count. (Uses unresolved extern callbacks, so run on
  // POSIX where object linking supplies the host definitions directly.)
  if (!isWindows) {
    const gb36Dir = join(root, "gb36");
    const gb36Inc = join(gb36Dir, "include");
    mkdirSync(gb36Inc, { recursive: true });
    const gb36Main = join(gb36Dir, "Main.tz");
    const gb36Source = `extern def host_step :: i64 -> i64
extern def host_inner :: i64 -> i64

export def divide :: i64 -> i64 -> i64
fn divide a b = a / b

export def through :: i64 -> i64
fn through divisor = host_inner divisor + 1

export def nested :: i64 -> i64
fn nested divisor =
    let cell = Mutex.create 1i64
    let shared = ref cell
    Mutex.with_lock shared (\\_ -> {
        let _ = host_step divisor;
        Mutex.with_lock shared (\\value -> deref value)
    })

export def reload :: i64 -> i64
fn reload divisor =
    let cell = Mutex.create (Array.init 32 (\\i -> i + 1))
    let shared = ref cell
    Mutex.with_lock shared (\\table -> {
        let first = ref (deref table)[0];
        let _ = host_step divisor;
        Mutex.with_lock shared (\\other -> deref other = Array.init 32 (\\i -> 1000 + i));
        deref first
    })

export def tally :: i64 -> i64
fn tally items =
    let total = Arc.new (Mutex.create 0i64)
    let shared = Arc.share (ref total)
    let _ = Parallel.init items (\\index -> {
        Mutex.with_lock (Arc.get (ref shared)) (\\sum -> {
            let before = deref sum;
            let _ = host_step index;
            deref sum = before + 1
        });
        index
    })
    Mutex.with_lock (Arc.get (ref total)) (\\sum -> deref sum)

export def calls :: i64 -> i64
fn calls divisor =
    let results = Parallel.init 32768 (\\index -> if index % 4096 == 0 then host_step divisor else 0)
    Array.sum (ref results)

export def spread :: i64 -> i64
fn spread divisor =
    let results = Parallel.init 4 (\\index -> 100 / (divisor + index))
    Array.sum (ref results)

export def stuck :: i64
fn stuck =
    match DataChannel.bounded 1 with
    | (sender, receiver) ->
        let got = match DataChannel.recv (ref receiver) with | Maybe.Some value -> value | Maybe.None -> 0i64
        Owned.drop sender
        got
`;
    const { writeFileSync } = await import("node:fs");
    writeFileSync(gb36Main, gb36Source);
    const gb36Host = join(gb36Dir, "host.c");
    writeFileSync(gb36Host, `#undef NDEBUG
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#if defined(__APPLE__)
#include <malloc/malloc.h>
#elif defined(__linux__)
#include <malloc.h>
#endif
#include "gb36.h"

static int mode = 0; /* 0: divide, 1: through, 2: tally */
static atomic_int tally_once = 0;

int64_t tsuzuri_host_Main_host_inner(int64_t divisor) {
    return tz_divide(7, divisor);
}

int64_t tsuzuri_host_Main_host_step(int64_t divisor) {
    tsuzuri_trap_info trap;
    int64_t result = 0;
    if (mode == 2) {
        if (atomic_exchange(&tally_once, 1) == 0) {
            (void)tsuzuri_try_divide(&trap, &result, 7, 0);
            usleep(20000);
        }
        return 0;
    }
    usleep(1000);
    if (mode == 1) return tsuzuri_try_through(&trap, &result, divisor);
    return tsuzuri_try_divide(&trap, &result, 7, divisor);
}

static pthread_mutex_t sync_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t sync_cond = PTHREAD_COND_INITIALIZER;
static int child_done = 0;
static int parent_done = 0;

static void *trapped(void *unused) {
    tsuzuri_trap_info trap;
    int64_t result;
    dprintf(1, "spread: status %d\\n", tsuzuri_try_spread(&trap, &result, 0));
    pthread_mutex_lock(&sync_lock);
    child_done = 1;
    pthread_cond_signal(&sync_cond);
    while (!parent_done) pthread_cond_wait(&sync_cond, &sync_lock);
    pthread_mutex_unlock(&sync_lock);
    return unused;
}

int main(int argc, char **argv) {
    int64_t divisor = argc > 2 ? argv[2][0] - '0' : 0;
    if (!strcmp(argv[1], "nested")) dprintf(1, "nested: %lld\\n", (long long)tz_nested(divisor));
    if (!strcmp(argv[1], "reload")) dprintf(1, "reload: %lld\\n", (long long)tz_reload(divisor));
    if (!strcmp(argv[1], "tally")) {
        mode = 2;
        dprintf(1, "tally: %lld\\n", (long long)tz_tally(16384));
    }
    if (!strcmp(argv[1], "calls")) {
        mode = 0;
        dprintf(1, "calls: %lld\\n", (long long)tz_calls(divisor));
    }
    if (!strcmp(argv[1], "calls_through")) {
        mode = 1;
        dprintf(1, "calls_through: %lld\\n", (long long)tz_calls(divisor));
    }
    if (!strcmp(argv[1], "stuck")) {
        tsuzuri_trap_info trap;
        int64_t result;
        pthread_t thread;
        if (divisor == 0) {
            pthread_mutex_lock(&sync_lock);
            child_done = 0;
            parent_done = 0;
            pthread_mutex_unlock(&sync_lock);
            pthread_create(&thread, NULL, trapped, NULL);
            pthread_mutex_lock(&sync_lock);
            while (!child_done) pthread_cond_wait(&sync_cond, &sync_lock);
            pthread_mutex_unlock(&sync_lock);
        }
        dprintf(1, "stuck: status %d\\n", tsuzuri_try_stuck(&trap, &result));
        if (divisor == 0) {
            pthread_mutex_lock(&sync_lock);
            parent_done = 1;
            pthread_cond_signal(&sync_cond);
            pthread_mutex_unlock(&sync_lock);
            pthread_join(thread, NULL);
        }
    }
    if (!strcmp(argv[1], "leak")) {
        tsuzuri_trap_info trap;
        int64_t result;
        size_t after_100k = 0, after_200k = 0;
        for (int i = 0; i < 100000; i++) assert(tsuzuri_try_spread(&trap, &result, 0) == 1);
#if defined(__APPLE__)
        { malloc_statistics_t st; malloc_zone_statistics(NULL, &st); after_100k = st.size_in_use; }
#elif defined(__linux__) && defined(__GLIBC__)
        after_100k = (size_t)mallinfo2().uordblks;
#endif
        for (int i = 0; i < 100000; i++) assert(tsuzuri_try_spread(&trap, &result, 0) == 1);
#if defined(__APPLE__)
        { malloc_statistics_t st; malloc_zone_statistics(NULL, &st); after_200k = st.size_in_use; }
#elif defined(__linux__) && defined(__GLIBC__)
        after_200k = (size_t)mallinfo2().uordblks;
#endif
        size_t diff = after_200k > after_100k ? after_200k - after_100k : 0;
        dprintf(1, "leak: %zu\\n", diff);
        assert(diff < 100 * 1024);
    }
    return 0;
}
`);
    execute(compiler, ["build", gb36Main, "--emit", "header", "--trap-mode", "return", "-o", join(gb36Inc, "gb36.h")]);
    for (const [label, extraFlags] of [["-O0", ["-O0"]], ["-O3", ["-O3"]], ["fast", ["--backend", "fast"]]]) {
      const obj = join(gb36Dir, `gb36-${label}.o`);
      execute(compiler, ["build", gb36Main, "--emit", "object", "--trap-mode", "return", ...extraFlags, "-o", obj]);
      const exe = join(gb36Dir, `host-${label}`);
      execute(clang, ["-std=c11", "-O1", "-pthread", ...sanitizer, `-I${gb36Inc}`, gb36Host, obj, "-o", exe]);

      const nested1 = execute(exe, ["nested", "1"], false);
      const nested0 = execute(exe, ["nested", "0"], false);
      assert.notEqual(nested1.status, 0);
      assert.notEqual(nested0.status, 0);
      assert.match(nested1.stderr, /Mutex\.with_lock cannot be nested/);
      assert.equal(nested0.stderr, nested1.stderr, `nested ${label}`);

      const reload0 = execute(exe, ["reload", "0"], false);
      assert.notEqual(reload0.status, 0);
      assert.match(reload0.stderr, /Mutex\.with_lock cannot be nested/, `reload ${label}`);

      const tally = execute(exe, ["tally", "0"]);
      assert.equal(tally.stdout.trim(), "tally: 16384", `tally ${label}`);

      for (const env of [{}, { TSUZURI_MAXPROCS: "1" }]) {
        for (const cmd of ["calls", "calls_through"]) {
          const run = execute(exe, [cmd, "0"], true, env);
          assert.equal(run.stdout.trim(), `${cmd}: 8`, `${cmd} ${label} ${JSON.stringify(env)}`);
        }
      }
      if (label === "-O3") {
        for (let iter = 0; iter < 19; iter++) {
          assert.equal(execute(exe, ["calls", "0"]).stdout.trim(), "calls: 8");
          assert.equal(execute(exe, ["calls_through", "0"]).stdout.trim(), "calls_through: 8");
        }
        const stuck = spawnSync(exe, ["stuck", "0"], { cwd: repository, encoding: "utf8", timeout: 10_000 });
        assert.ifError(stuck.error);
        assert.equal(stuck.status, 0, `${stuck.stdout}\n${stuck.stderr}`);
        assert.match(stuck.stdout, /^spread: status 1\nstuck: status 1\n$/);
        assert.match(stuck.stderr, /all tzroutines are asleep - deadlock!/);

        const leak = execute(exe, ["leak", "0"]);
        assert.match(leak.stdout, /^leak: \d+\n$/);
      }
    }

    // Split two-object link: `nested` compiled without `--trap-mode return`, `divide` with it.
    const splitDir = join(gb36Dir, "split");
    const outerDir = join(splitDir, "outer");
    const innerDir = join(splitDir, "inner");
    mkdirSync(outerDir, { recursive: true });
    mkdirSync(innerDir, { recursive: true });
    const outerTz = join(outerDir, "Outer.tz");
    const innerTz = join(innerDir, "Inner.tz");
    writeFileSync(outerTz, `extern def host_step :: i64 -> i64
export def nested :: i64 -> i64
fn nested divisor =
    let cell = Mutex.create 1i64
    let shared = ref cell
    Mutex.with_lock shared (\\_ -> {
        let _ = host_step divisor;
        Mutex.with_lock shared (\\value -> deref value)
    })
`);
    writeFileSync(innerTz, `export def divide :: i64 -> i64 -> i64
fn divide a b = a / b
`);
    const outerObj = join(splitDir, "outer.o");
    const innerObj = join(splitDir, "inner.o");
    const splitHost = join(splitDir, "split.c");
    const innerHdr = join(splitDir, "inner.h");
    const outerHdr = join(splitDir, "outer.h");
    execute(compiler, ["build", outerTz, "--emit", "object", "-O0", "-o", outerObj]);
    execute(compiler, ["build", outerTz, "--emit", "header", "-o", outerHdr]);
    execute(compiler, ["build", innerTz, "--emit", "object", "--trap-mode", "return", "-O0", "-o", innerObj]);
    execute(compiler, ["build", innerTz, "--emit", "header", "--trap-mode", "return", "-o", innerHdr]);
    writeFileSync(splitHost, `#include <stdint.h>
#include "inner.h"
#include "outer.h"
int64_t tsuzuri_host_Outer_host_step(int64_t divisor) {
    tsuzuri_trap_info trap;
    int64_t result = 0;
    return tsuzuri_try_divide(&trap, &result, 7, divisor);
}
int main(void) { return (int)tz_nested(0); }
`);
    const splitExe = join(splitDir, "split");
    execute(clang, ["-std=c11", "-O1", "-pthread", `-I${splitDir}`, splitHost, outerObj, innerObj, "-o", splitExe]);
    const splitRun = execute(splitExe, [], false);
    assert.notEqual(splitRun.status, 0);
    assert.match(splitRun.stderr, /Mutex\.with_lock cannot be nested/, splitRun.stderr);
  }
  console.log("trap_return_sync: a trap inside Mutex.with_lock releases the lock, and a deadlock or a trap in a channel program is a trap of the call (object and linked IR, 1, 2 and 8 Ps, -O0 and -O3)");
} finally {
  rmSync(root, { recursive: true, force: true });
}
