// The tzroutine runtime on its own (TZ01): builds tests/tzroutine_runtime.c, which includes
// src/runtime/tzroutine.c with the asynchronous preemption of TZ10 Phase 2, at -O0 and -O3 and runs
// every case with 1, 2 and 4 Ps. TSUZURI_TSAN=1
// adds a ThreadSanitizer build and TSUZURI_ASAN=1 an AddressSanitizer and UBSan build (each case
// once, with 4 Ps). On an Apple silicon Mac with Rosetta it also runs the x86-64 build. A build with
// src/runtime/stack.c and -DTZ_STACK_GUARD checks that a tzroutine's overflow is reported. On Windows
// (TZ01 Phase 2) TSUZURI_CLANG is the MSVC ABI clang and the builds link with lld. On macOS a build with
// -DTZR_OBJC_POOLS (M10) runs every case with the scheduler's autorelease pools.
//
// usage: node tests/tzroutine_runtime.mjs        (TSUZURI_CLANG names clang, default `clang`)
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-tzroutine-"));
const source = "tests/tzroutine_runtime.c";
const cases = ["spawn", "tree", "pingpong", "mpmc", "select", "relay", "mutex", "waitgroup", "sleep",
  "external", "deep", "fp", "stack_size", "tiered_stacks", "failures", "fp_mode", "wake_many", "count_after_join", "detector",
  "starvation", "select_same", "boundary", "report", "blocking", "donor", "timer_channel", "timer_stop", "timer_senders",
  "ticker", "ticker_drop", "after_func", "boundary_timers", "sleep_ms_hook", "timer_hires", "mutex32", "rwmutex", "rw_writers_first", "once", "cond",
  "semaphore", "context_tree", "context_deadline", "context_release", "context_deadline_race", "context_after",
  "context_expire_boundary",
  "parallel", "scope_run",
  "blocking_handoff", "blocking_reacquire", "blocking_deadlock", "blocking_short_calls", "blocking_callback", "callback_urgent", "locked_thread", "locked_guarantee", "locked_yield", "locked_yielders",
  "netpoll_pipe", "netpoll_timeout", "netpoll_close", "netpoll_race", "netpoll_et_keepalive", "netpoll_shared", "netpoll_batch_and_local_timers", "netpoll_high_concurrency_and_cancel",
  "dchan_ring", "dchan_waits", "dchan_close", "dchan_lock", "dchan_deadlock",
  "preempt_flag", "preempt_sysmon", "preempt_async", "preempt_async_values", "preempt_async_sve", "preempt_async_runtime",
  "preempt_async_ignored", "preempt_async_forward", "preempt_async_edges", "preempt_idle",
  "callback_scope_host_thread", "callback_scope_nested", "pseudo_outside_detector",
  "pseudo_without_entry", "pseudo_reenters_runtime",
  "anchor_tokens", "anchor_nested", "anchor_dying", "anchor_reset_epoch",
  "anchor_generation_retire", "anchor_threads", "anchor_pin", "anchor_shared", "anchor_shared_deadlock",
  "blocking_handoff_ring", "yield_wakes", "inject_locked", "blocking_record",
  "callback_release_pin",
  "long_sleep"];
const windows = process.platform === "win32";
const platformFlags = windows
  ? [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"]
  : ["-pthread"];
// After the inputs, for linkers with --as-needed: glibc keeps fegetround and fesetround in libm.
const libraries = windows ? ["-lws2_32"] : ["-lm"];
// The cases whose children end by a signal, which a sanitizer reports in its own way.
const signalled = new Set(["stack_size", "failures"]);

function execute(program, args, environment = {}, success = true) {
  const result = spawnSync(program, args, {
    cwd: root, encoding: "utf8", timeout: 300_000, maxBuffer: 16 * 1024 * 1024,
    env: { ...process.env, ...environment },
  });
  if (result.error) throw result.error;
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")} ${JSON.stringify(environment)}\n${result.stdout}\n${result.stderr}`);
  // G68: a case that had to do its work again says "(attempt N of M)" with N > 1. The line goes to the
  // log, so that CI's records give the frequency.
  const repeated = result.stdout.match(/^.*\(attempt (?!1 )\d+ of \d+\)$/m);
  if (repeated) console.log(`${program} ${args.join(" ")} ${JSON.stringify(environment)}: ${repeated[0]}`);
  return result;
}

function build(name, flags, extra = []) {
  const binary = join(temporary, windows ? `${name}.exe` : name);
  // TZ10 Phase 2: the asynchronous preemption that the driver builds into an executable; the cases
  // put their "generated code" in its section. Windows and ThreadSanitizer keep Phase 1.
  execute(clang, ["-std=c11", "-Wall", "-Wextra", "-Werror", "-DTZ_ASYNC_PREEMPT", ...flags, ...platformFlags, source, ...extra, ...libraries, "-o", binary]);
  return binary;
}

let runs = 0;
try {
  for (const optimization of ["-O0", "-O3"]) {
    const binary = build(`tzroutine${optimization}`, [optimization]);
    for (const procs of ["1", "2", "4"]) {
      for (const name of cases) {
        const result = execute(binary, [name], { TSUZURI_MAXPROCS: procs });
        // Whether the machine had SVE, which only CI's linux-arm64 has: the case says so.
        if (name === "preempt_async_sve" && procs === "1") console.log(`${optimization}: ${result.stdout.trim()}`);
        if (name === "netpoll_high_concurrency_and_cancel" && procs === "4") console.log(`${optimization}: ${result.stdout.trim()}`);
        runs++;
      }
    }
    if (process.platform === "linux") {
      // PR21 Phase 2: exercise the explicit epoll fallback path on Linux alongside default io_uring.
      for (const name of ["netpoll_pipe", "netpoll_timeout", "netpoll_close", "netpoll_race", "netpoll_et_keepalive", "netpoll_shared", "netpoll_batch_and_local_timers", "netpoll_high_concurrency_and_cancel"]) {
        execute(binary, [name], { TSUZURI_MAXPROCS: "4", TSUZURI_NETPOLL: "epoll" });
        runs++;
      }
    }
  }
  if (!windows) {
    // With stack.c, a tzroutine that overflows its stack is reported like any other thread.
    const guarded = build("tzroutine-guarded", ["-O2", "-DTZ_STACK_GUARD"], ["-x", "c", "src/runtime/stack.c"]);
    // The messages that the generated code's traps print (tsuzuri_tz_report).
    const reported = execute(guarded, ["child-report"], {}, false);
    assert.equal(reported.status, 47);
    assert.deepEqual(reported.stderr.trim().split("\n"), ["send on closed Channel", "close of closed Channel",
      "negative WaitGroup counter", "Mutex.with_lock cannot be nested",
      "a tzroutine cannot yield or wait inside Mutex.with_lock; move the call outside the critical section",
      "RwMutex cannot be locked again by the tzroutine that holds it", "Semaphore released more than it acquired",
      "Semaphore weight is negative or larger than its capacity"]
      .map(message => `Tsuzuri runtime: ${message}`));
    const overflow = execute(guarded, ["child-overflow"], {}, false);
    assert.equal(overflow.signal, "SIGABRT", `${overflow.status} ${overflow.signal}\n${overflow.stderr}`);
    assert.match(overflow.stderr, /^trap: stack overflow$/m);
    const smallOverflow = execute(guarded, ["child-small-overflow"], {}, false);
    assert.equal(smallOverflow.signal, "SIGABRT", `${smallOverflow.status} ${smallOverflow.signal}\n${smallOverflow.stderr}`);
    assert.match(smallOverflow.stderr, /^trap: stack overflow$/m);
    const mediumJump = execute(guarded, ["child-medium-jump"], {}, false);
    assert.equal(mediumJump.signal, "SIGABRT", `${mediumJump.status} ${mediumJump.signal}\n${mediumJump.stderr}`);
    assert.match(mediumJump.stderr, /^trap: stack overflow$/m);
    if (process.platform === "linux") {
      // With an unlimited stack the main thread's bounds are unknown, and the scheduler still installs
      // the handler that reports a tzroutine's overflow.
      const unlimited = execute("sh", ["-c", 'ulimit -s unlimited && exec "$0" child-overflow', guarded], {}, false);
      assert.equal(unlimited.signal, "SIGABRT", `${unlimited.status} ${unlimited.signal}\n${unlimited.stderr}`);
      assert.match(unlimited.stderr, /^trap: stack overflow$/m);
    }
    for (const name of cases) {
      execute(guarded, [name], { TSUZURI_MAXPROCS: "4" });
      runs++;
    }
  }
  if (process.platform === "darwin" && process.arch === "arm64" && spawnSync("arch", ["-x86_64", "/usr/bin/true"]).status === 0) {
    const binary = build("tzroutine-x86_64", ["-arch", "x86_64", "-O2"]);
    for (const name of cases) {
      execute("arch", ["-x86_64", binary, name], { TSUZURI_MAXPROCS: "4" });
      runs++;
    }
  }
  if (process.platform === "darwin") {
    // M10: the runtime of an Objective-C image, whose scheduler runs each tzroutine inside an
    // autorelease pool of its thread. Every case runs with the pools too, and `objc_pools` checks
    // them against libobjc.
    for (const optimization of ["-O0", "-O3"]) {
      const binary = build(`tzroutine-objc${optimization}`, [optimization, "-DTZR_OBJC_POOLS"], ["-lobjc"]);
      for (const procs of ["1", "4"]) {
        for (const name of [...cases, "objc_pools"]) {
          execute(binary, [name], { TSUZURI_MAXPROCS: procs });
          runs++;
        }
      }
    }
  }
  const sanitizers = [];
  if (process.env.TSUZURI_TSAN === "1") sanitizers.push(["tsan", ["-fsanitize=thread"], { TSAN_OPTIONS: "halt_on_error=1" }]);
  if (process.env.TSUZURI_ASAN === "1") sanitizers.push(["asan", ["-fsanitize=address,undefined"], { ASAN_OPTIONS: "detect_leaks=0:detect_stack_use_after_return=1", UBSAN_OPTIONS: "halt_on_error=1" }]);
  for (const [name, flags, environment] of sanitizers) {
    const binary = build(`tzroutine-${name}`, ["-O1", "-g", ...flags]);
    for (const test of cases.filter(test => !signalled.has(test))) {
      execute(binary, [test], { TSUZURI_MAXPROCS: "4", ...environment });
      runs++;
    }
  }
  console.log(`tzroutine runtime: ${runs} runs passed`);
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
