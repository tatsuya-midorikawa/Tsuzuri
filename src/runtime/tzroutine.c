/* The tzroutine runtime (TZ01, D-61): M:N scheduler, stacks, context switch, parking lot, timers,
 * channels and select. POSIX (macOS, Linux) and Windows (TZ01 Phase 2, src/runtime/tzroutine-windows.h)
 * on aarch64 and x86-64. The generated code calls the tsuzuri_tz_ functions (TZ02 and later);
 * everything else is internal.
 *
 * Names: G = one tzroutine (or the pseudo-G of a thread that is not a scheduler worker), M = an OS
 * thread of the scheduler, P = the right to run tzroutines (there are `nprocs` of them).
 *
 * Rules that keep it correct (each one is checked by tests/tzroutine_runtime.c):
 *  R1. A G never holds a tzr_lock across a context switch, except the locks that tzr_park releases
 *      on g0 after the switch (the waiter is fully off its stack before anyone can wake it).
 *  R2. Thread-local state is read only through tzr_this_m(), which is noinline: code after a switch
 *      may run on another thread, so no TLS address may be kept across tzr_park or tzr_yield.
 *  R3. Lock order: tzr_sched.lock is innermost. Channel locks (sorted by address in select), parking-lot
 *      bucket locks and tzr_timers.lock may be held while tzr_sched.lock is taken (tzr_ready), never after.
 *  R4. Only a tzr_lock may be released by tzr_park's unlock callback (never a pthread mutex).
 *
 * TZR_SINGLE (TZ03) builds the channels alone for the default WebAssembly target, where one thread
 * runs the whole program and nothing is imported; see the section "one thread" below.
 *
 * TZR_JSPI (TZ09) builds the whole runtime for --wasm-feature jspi: src/runtime/tzroutine-jspi.h
 * replaces the OS calls and the M:N scheduler below with the Gs of one thread that suspend through
 * JSPI, and the blocking calls, sysmon and the netpoller are left out.
 */
#if defined(TZR_SINGLE)
/* ---------------------------------------------------------------- one thread (TZR_SINGLE) */

/* The default WebAssembly target runs one thread and a program there spawns no tzroutine (the
 * driver refuses one that does). So there is one G, the locks do nothing, and an operation that
 * would wait finds that nobody can wake it: tzr_park returns 1, the deadlock status, and the
 * generated code traps at the call, as DataChannel's channel-wasm.ll does. A waiter is unlinked
 * before its operation returns, so no queue holds a sudog when another operation runs. No thread,
 * mapping, TLS, signal or standard error is used: the object imports nothing. */
#include <stdatomic.h>
#include <stddef.h>
#include <stdint.h>
#define memcpy __builtin_memcpy
#define memset __builtin_memset
#ifndef TZR_API
#define TZR_API __attribute__((weak, visibility("hidden")))
#endif
#ifndef TZR_TRAP
#define TZR_TRAP() __builtin_trap()
#endif

typedef struct { uint32_t word; uint32_t pad; } tzr_lock;
static inline void tzr_lock_acquire(tzr_lock *l) { (void)l; }
static inline void tzr_lock_release(tzr_lock *l) { (void)l; }

enum { TZR_KIND_ROUTINE, TZR_KIND_THREAD };
typedef struct tzr_g tzr_g;
typedef struct tzr_sudog tzr_sudog;
typedef struct tzr_chan tzr_chan;
struct tzr_g {
    int kind;
    tzr_sudog *param;
    _Atomic uint32_t select_done;
    uint64_t rand;
};

static tzr_g tzr_single = {.kind = TZR_KIND_THREAD, .rand = 0x2545F4914F6CDD1DULL};
static tzr_g *tzr_current(void) { return &tzr_single; }

static int tzr_park(void (*unlock)(void *), void *arg, const char *reason) {
    (void)reason;
    if (unlock) unlock(arg);
    return 1;
}

static void tzr_ready(tzr_g *g) { (void)g; }
static void tzr_ready_unlock(tzr_g *g, tzr_lock *lock) {
    (void)g;
    (void)lock;
}

/* No standard error: the trap at the call site is the report. */
TZR_API void tsuzuri_tz_report(int32_t what) { (void)what; }

static void tzr_fatal(const char *message) {
    (void)message;
    __builtin_trap();
}

static uint64_t tzr_anchor_thread_id(void) { return 1; }
static uint64_t tzr_anchor_pin_current(void) { return 0; }
static void tzr_anchor_unpin_current(uint64_t gid) { (void)gid; }
static void tzr_anchor_overflow(void) { __builtin_trap(); }

/* xorshift64*, as the scheduler's: the choice among the ready cases of a select. */
static uint64_t tzr_rand(uint64_t *state) {
    uint64_t x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    return x * 0x2545F4914F6CDD1DULL;
}

/* Routine's questions: one thread, and no tzroutine but the caller's. */
TZR_API void tsuzuri_tz_yield(void) {}
TZR_API int64_t tsuzuri_tz_count(void) { return 1; }
TZR_API int64_t tsuzuri_tz_max_procs(void) { return 1; }
TZR_API int64_t tsuzuri_tz_cpu_count(void) { return 1; }

/* The sync types of TZ06 on one thread: a held lock is held by the one G, so taking it again is
 * the nesting that traps, and a wait that nobody can end is a deadlock (status 2). */
TZR_API int32_t tsuzuri_tz_mutex32_lock(_Atomic uint32_t *word) {
    if (atomic_load_explicit(word, memory_order_relaxed) != 0) return 1;
    atomic_store_explicit(word, 1, memory_order_relaxed);
    return 0;
}
TZR_API void tsuzuri_tz_mutex32_unlock(_Atomic uint32_t *word) { atomic_store_explicit(word, 0, memory_order_relaxed); }
TZR_API int32_t tsuzuri_tz_rw_read_lock(_Atomic uint64_t *word) {
    if (atomic_load_explicit(word, memory_order_relaxed) != 0) return 1;
    atomic_store_explicit(word, 1, memory_order_relaxed);
    return 0;
}
TZR_API void tsuzuri_tz_rw_read_unlock(_Atomic uint64_t *word) { atomic_store_explicit(word, 0, memory_order_relaxed); }
TZR_API int32_t tsuzuri_tz_rw_write_lock(_Atomic uint64_t *word) { return tsuzuri_tz_rw_read_lock(word); }
TZR_API void tsuzuri_tz_rw_write_unlock(_Atomic uint64_t *word) { atomic_store_explicit(word, 0, memory_order_relaxed); }
TZR_API int32_t tsuzuri_tz_held_depth(void) { return 0; }
TZR_API void tsuzuri_tz_held_restore(int32_t depth) { (void)depth; }
TZR_API int32_t tsuzuri_tz_once_begin(_Atomic uint64_t *word) {
    uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
    if (s == 2) return 0;
    if (s == 1) return 2; /* the function calls its own Once */
    atomic_store_explicit(word, 1, memory_order_relaxed);
    return 1;
}

TZR_API void tsuzuri_tz_once_end(_Atomic uint64_t *word) { atomic_store_explicit(word, 2, memory_order_relaxed); }
TZR_API int32_t tsuzuri_tz_cond_wait(_Atomic uint64_t *sequence, _Atomic uint32_t *mutex, uint64_t observed) {
    (void)sequence;
    (void)mutex;
    (void)observed;
    return 2;
}
TZR_API void tsuzuri_tz_cond_wake(_Atomic uint64_t *sequence, int64_t n) {
    (void)n;
    atomic_fetch_add_explicit(sequence, 1, memory_order_relaxed);
}
TZR_API int32_t tsuzuri_tz_sem_acquire(_Atomic uint64_t *word, uint64_t weight, int32_t block) {
    uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
    if (s >= weight) {
        atomic_store_explicit(word, s - weight, memory_order_relaxed);
        return 0;
    }
    return block ? 2 : 1;
}
TZR_API int32_t tsuzuri_tz_sem_release(_Atomic uint64_t *word, uint64_t weight, uint64_t capacity) {
    uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
    if (weight > capacity - s) return 1;
    atomic_store_explicit(word, s + weight, memory_order_relaxed);
    return 0;
}
TZR_API int32_t tsuzuri_tz_waitgroup_add(_Atomic uint64_t *word, int64_t delta) {
    uint64_t v = atomic_load_explicit(word, memory_order_relaxed) + (uint64_t)delta;
    atomic_store_explicit(word, v, memory_order_relaxed);
    return v > (uint64_t)INT64_MAX;
}
TZR_API int32_t tsuzuri_tz_waitgroup_wait(_Atomic uint64_t *word) {
    return atomic_load_explicit(word, memory_order_relaxed) == 0 ? 0 : 2;
}

#else
#if defined(TZR_JSPI)
#include "tzroutine-jspi.h"
#else
#if defined(_WIN32)
static void tzr_fatal(const char *message);
#include "tzroutine-windows.h"
#else
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#if defined(__APPLE__)
#include <os/lock.h>
#endif
#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__NetBSD__) || defined(__OpenBSD__)
#include <sys/event.h>
#endif
#if defined(__linux__)
#include <linux/futex.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/syscall.h>
#ifndef POLLRDHUP
#define POLLRDHUP 0x2000
#endif
#ifndef ECANCELED
#define ECANCELED 125
#endif
#endif
#endif

#if defined(__has_feature)
#if __has_feature(thread_sanitizer)
#define TZR_TSAN 1
#endif
#endif
#if defined(TZR_TSAN)
#include <sanitizer/tsan_interface.h>
/* TSan must be told about every stack switch. Flag 0 makes the switch order memory, which is what
 * it does: the same OS thread runs both sides. Cross-thread hand-offs still need the run-queue
 * and lock synchronization, and TSan checks those. */
#define TZR_TSAN_SWITCH(fiber) __tsan_switch_to_fiber((fiber), 0)
#else
#define TZR_TSAN_SWITCH(fiber) ((void)0)
#endif

#if defined(__has_feature)
#if __has_feature(address_sanitizer)
#define TZR_ASAN 1
#endif
#endif
#if defined(__SANITIZE_ADDRESS__) && !defined(TZR_ASAN)
#define TZR_ASAN 1
#endif
#if defined(TZR_ASAN) && defined(_WIN32)
#error "tzroutine: AddressSanitizer is supported on POSIX only (a fiber's stack bounds are the OS's)"
#endif
#if defined(TZR_ASAN)
/* ASan keeps a fake stack per stack (detect_stack_use_after_return): each switch tells it which stack
 * runs next, and the context that resumes takes its own fake stack back. */
#include <sanitizer/common_interface_defs.h>
#define TZR_ASAN_START(save, bottom, size) __sanitizer_start_switch_fiber((save), (bottom), (size))
#define TZR_ASAN_FINISH(save, bottom, size) __sanitizer_finish_switch_fiber((save), (bottom), (size))
#endif

#if !defined(__aarch64__) && !defined(__x86_64__)
#error "tzroutine: unsupported architecture"
#endif

/* TZ10 Phase 2: the asynchronous preemption of a G that runs generated code without checks. The
 * driver defines TZ_ASYNC_PREEMPT for an executable whose generated code is in its own section;
 * ThreadSanitizer delivers a signal later, with a copy of the context, so it keeps Phase 1. */
#if defined(TZ_ASYNC_PREEMPT) && !defined(TZR_TSAN) && (defined(__APPLE__) || defined(__linux__))
#define TZR_ASYNC 1
#include <signal.h>
#endif

#ifndef TZR_API
#define TZR_API __attribute__((weak, visibility("hidden")))
#endif
#ifndef TZR_TRAP
#define TZR_TRAP() __builtin_trap()
#endif
#define TZR_NOINLINE __attribute__((noinline))
#define TZR_MAXPROCS 256
#define TZR_RUNQ 256
enum { TZR_CLASS_SMALL = 0, TZR_CLASS_MEDIUM = 1, TZR_CLASS_DEFAULT = 2, TZR_STACK_CLASSES = 3 };
#define TZR_GUARD (128u * 1024u)
#define TZR_SMALL_GUARD (16u * 1024u)
#define TZR_DEFAULT_STACK (1024u * 1024u)
#if defined(TZR_ASAN) || defined(TZR_TSAN)
/* Sanitizer redzones and shadow spills expand stack frames after static IR analysis. */
#define TZR_IS_SANITIZED 1
#define TZR_CLASS0_USABLE (256u * 1024u)
#define TZR_CLASS1_USABLE (512u * 1024u)
#else
#define TZR_IS_SANITIZED 0
#define TZR_CLASS0_USABLE (48u * 1024u)
#define TZR_CLASS1_USABLE (128u * 1024u)
#endif
#define TZR_SLAB_BYTES (2u * 1024u * 1024u)
#define TZR_MAX_EMPTY_SLABS 2
#if defined(_WIN32)
/* A fiber's committed stack cannot be given back (tzr_stack_trim is a no-op); small-class fibers
 * start with 8-16 KiB committed, so their caches stay larger without holding GiBs of commit. */
#define TZR_STACK_CACHE_C0 2048
#define TZR_STACK_CACHE_C1 256
#define TZR_STACK_CACHE 64
#else
#define TZR_STACK_CACHE_C0 8192
#define TZR_STACK_CACHE_C1 2048
#define TZR_STACK_CACHE 1024
#endif
#define TZR_P_GFREE 64

/* M10: the autorelease pools of an Objective-C image. The driver defines TZR_OBJC_POOLS for the
 * runtime of a program that the compiler made an Objective-C image, and for no other: an M then
 * runs each G inside a pool of its own thread (tzr_execute), so that what a tzroutine autoreleases
 * is released when the tzroutine gives its thread back (a wait, a yield, a preemption, its end)
 * and not never, as on a thread without a pool. The two functions are the ABI of clang's
 * `@autoreleasepool`, which no SDK header declares.
 *
 * The pop runs the `dealloc` of those objects on g0, so g0 gets the stack of a G for them. */
#if defined(TZR_OBJC_POOLS)
void *objc_autoreleasePoolPush(void);
void objc_autoreleasePoolPop(void *pool);
#define TZR_G0_STACK TZR_DEFAULT_STACK
#else
#define TZR_G0_STACK (256u * 1024u) /* g0 runs only the scheduler */
#endif
#define TZR_LOCAL_CACHE 256 /* finished default-class Gs kept untrimmed in all the Ps' lists together */
#define TZR_RUNNEXT_TURNS 61 /* takes from runnext in a row before the local ring gets a turn */

/* ---------------------------------------------------------------- failure */

#if defined(__APPLE__) && defined(TZ_REPORT_OSLOG)
/* M19, src/runtime/oslog-darwin.c: an Apple executable whose standard error is closed or /dev/null
 * sends its reports to unified logging. Only the driver's unit of an executable defines the macro. */
int32_t tsuzuri_report_to_log(void);
void tsuzuri_report_whole(int32_t category, const char *text, int64_t length);
#endif

#if !defined(_WIN32)
static void tzr_report(const char *text, size_t length) {
#if defined(__APPLE__) && defined(TZ_REPORT_OSLOG)
    if (tsuzuri_report_to_log()) {
        tsuzuri_report_whole(1, text, (int64_t)length);
        return;
    }
#endif
    fwrite(text, 1, length, stderr);
    fflush(stderr);
}
#endif

static void tzr_fatal(const char *message) {
    char buffer[512];
    int length = snprintf(buffer, sizeof buffer, "Tsuzuri runtime: %s\n", message);
    if (length > 0) {
        size_t count = (size_t)length < sizeof buffer ? (size_t)length : sizeof buffer - 1;
        tzr_report(buffer, count);
    }
    abort();
}

#if defined(TZ_STACK_GUARD)
/* src/runtime/stack.c: the alternate signal stack of a thread, and the hook its handler asks first. */
void tsuzuri_stack_scheduler_thread(void);
extern _Atomic(int32_t (*)(uintptr_t)) tsuzuri_stack_guard_hook;
#endif
TZR_API int32_t tsuzuri_tz_stack_guard_hit(uintptr_t address);

/* The blocking-call hooks (TZ08): os.c, io.c, net.c and gpu.c call them around a call that may wait
 * for the OS, and the scheduler sets them when it starts (tzr_init), so that a tzroutine in such a
 * call lets sysmon give its P away. The parts of the runtime are one translation unit, so the first
 * part that has this block defines them; a program without tzroutines leaves them null. */
#ifndef TSUZURI_BLOCKING_HOOKS_DEFINED
#define TSUZURI_BLOCKING_HOOKS_DEFINED
#include <stdatomic.h>
/* Windows has no weak data: a selectany definition is shared by the units that define it (the runner of
 * `tsuzuri test` compiles each part of the runtime alone). */
#if defined(_WIN32)
__attribute__((selectany)) void (*_Atomic tsuzuri_blocking_enter_hook)(void) = 0;
__attribute__((selectany)) void (*_Atomic tsuzuri_blocking_exit_hook)(void) = 0;
#else
__attribute__((weak, visibility("hidden"))) void (*_Atomic tsuzuri_blocking_enter_hook)(void);
__attribute__((weak, visibility("hidden"))) void (*_Atomic tsuzuri_blocking_exit_hook)(void);
#endif
#define TZ_BLOCKING_CALL(hook)                                                                   \
    do {                                                                                         \
        void (*tz_blocking_hook)(void) = atomic_load_explicit(&(hook), memory_order_acquire);   \
        if (tz_blocking_hook != 0) tz_blocking_hook();                                          \
    } while (0)
#define TZ_BLOCKING_ENTER() TZ_BLOCKING_CALL(tsuzuri_blocking_enter_hook)
#define TZ_BLOCKING_EXIT() TZ_BLOCKING_CALL(tsuzuri_blocking_exit_hook)
#endif

/* net.c's hooks (TZ08 Phase 2), which the scheduler sets when it starts: the wait of a tzroutine for
 * a socket, in the netpoller (0 ready, 1 timed out, -1 when net.c must poll itself), and the close of
 * a socket, before the descriptor closes (the waits for it end). A wait asks `open(handle,
 * descriptor)` (handle 0: none) under the lock that the close hook takes, and net.c forgets the
 * handle before it calls the close hook: a wait either finds its handle closed and does not start, or
 * is woken by the close, also when the descriptor is taken by another socket in between. Defined by
 * the first part that has this block. */
#ifndef TSUZURI_NET_HOOKS_DEFINED
#define TSUZURI_NET_HOOKS_DEFINED
#if defined(_WIN32)
__attribute__((selectany)) int32_t (*_Atomic tsuzuri_net_wait_hook)(intptr_t descriptor, int32_t write, int64_t timeout,
                                                                     int32_t (*open)(int64_t, intptr_t), int64_t handle) = 0;
__attribute__((selectany)) int32_t (*_Atomic tsuzuri_net_wait_ctx_hook)(intptr_t descriptor, int32_t write, int64_t timeout,
                                                                         int32_t (*open)(int64_t, intptr_t), int64_t handle,
                                                                         void *ctx) = 0;
__attribute__((selectany)) int32_t (*_Atomic tsuzuri_net_ctx_status_hook)(void *ctx) = 0;
__attribute__((selectany)) void (*_Atomic tsuzuri_net_close_hook)(intptr_t descriptor) = 0;
#else
__attribute__((weak, visibility("hidden"))) int32_t (*_Atomic tsuzuri_net_wait_hook)(
    intptr_t descriptor, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t), int64_t handle);
__attribute__((weak, visibility("hidden"))) int32_t (*_Atomic tsuzuri_net_wait_ctx_hook)(
    intptr_t descriptor, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t), int64_t handle, void *ctx);
__attribute__((weak, visibility("hidden"))) int32_t (*_Atomic tsuzuri_net_ctx_status_hook)(void *ctx);
__attribute__((weak, visibility("hidden"))) void (*_Atomic tsuzuri_net_close_hook)(intptr_t descriptor);
#if defined(__linux__)
__attribute__((weak, visibility("hidden"))) void (*_Atomic tsuzuri_net_dgram_read_hook)(intptr_t descriptor);
#endif
#endif
#endif

#if defined(_WIN32)
/* W35 / W39 / GC80: on Windows COFF, src/runtime/trap.c defines the hook structures strongly once;
 * a translation unit compiled without trap.c must name the same coalesced COMDAT fallback
 * `tz.weak.tsuzuri_trap_hooks` that `llvm::with_coff_comdats` and the fast backend emit, so
 * link.exe and lld-link see one weak-external default target across module.o and runtime.o. */
#ifndef TSUZURI_TRAP_HOOKS_DEFINED
#define TSUZURI_TRAP_HOOKS_DEFINED
struct tz_trap_hooks {
    void *(*owner)(void);
    void (*disown)(void *);
    void *reserved;
    void *(*allocate)(size_t);
    void (*release)(void *);
};
__attribute__((selectany)) struct tz_trap_hooks tz_weak_trap_hooks __asm__("tz.weak.tsuzuri_trap_hooks");
extern struct tz_trap_hooks tsuzuri_trap_hooks __attribute__((weak, alias("tz.weak.tsuzuri_trap_hooks")));
#endif
#ifndef TSUZURI_BOUNDARY_HOOKS_DEFINED
#define TSUZURI_BOUNDARY_HOOKS_DEFINED
#define TZ_BOUNDARY_HOOKS_PRESENT (&tsuzuri_boundary_hooks != NULL)
typedef struct {
    void *spawn_scope;
    uint32_t held_count;
    uint32_t locks;
    int32_t syscall_depth;
    int32_t host_depth;
    int32_t outside;
} tsuzuri_boundary_state;
struct tz_boundary_hooks {
    _Atomic(void (*)(tsuzuri_boundary_state *)) enter;
    _Atomic(void (*)(const tsuzuri_boundary_state *)) abandon;
};
extern __attribute__((weak)) struct tz_boundary_hooks tsuzuri_boundary_hooks;
#endif
#else
/* The hooks of src/runtime/trap.c, declared as trap.c declares them: without trap.c they are NULL.
 * `owner` says whether the thread is inside a trap boundary; `abandon` releases, after a trap that
 * a boundary caught, the locks that the trap left held (F10, TZ12). */
#ifndef TSUZURI_TRAP_HOOKS_DEFINED
#define TSUZURI_TRAP_HOOKS_DEFINED
/* Five pointers, as the IR of the host ABI reads them (`[5 x ptr]`, src/llvm_abi.rs): the public
   tsuzuri_alloc and tsuzuri_free call `allocate` and `release` when they are set, and `@tz.abi.take`
   in an ordinary native object calls `disown` when a buffer crosses into code outside the boundary
   (GC80). Slot 2 was the second hook of the task pool, which TZ12 removed. */
struct tz_trap_hooks {
    void *(*owner)(void);
    void (*disown)(void *);
    void *reserved;
    void *(*allocate)(size_t);
    void (*release)(void *);
};
__attribute__((weak, visibility("hidden"))) struct tz_trap_hooks tsuzuri_trap_hooks;
#endif
#ifndef TSUZURI_BOUNDARY_HOOKS_DEFINED
#define TSUZURI_BOUNDARY_HOOKS_DEFINED
typedef struct {
    void *spawn_scope;
    uint32_t held_count;
    uint32_t locks;
    int32_t syscall_depth;
    int32_t host_depth;
    int32_t outside;
} tsuzuri_boundary_state;
struct tz_boundary_hooks {
    _Atomic(void (*)(tsuzuri_boundary_state *)) enter;
    _Atomic(void (*)(const tsuzuri_boundary_state *)) abandon;
};
__attribute__((weak, visibility("hidden"))) struct tz_boundary_hooks tsuzuri_boundary_hooks;
#endif
#endif

#if !defined(_WIN32)
/* ---------------------------------------------------------------- OS calls (POSIX) */

/* The OS calls that tzroutine-windows.h maps to Win32, kept in small functions. */
typedef pthread_mutex_t tzr_mutex;
typedef pthread_cond_t tzr_cond;
#define TZR_MUTEX_INIT PTHREAD_MUTEX_INITIALIZER
#define TZR_COND_INIT PTHREAD_COND_INITIALIZER
static inline void tzr_mutex_lock(tzr_mutex *m) { pthread_mutex_lock(m); }
static inline void tzr_mutex_unlock(tzr_mutex *m) { pthread_mutex_unlock(m); }
static inline void tzr_cond_signal(tzr_cond *c) { pthread_cond_signal(c); }
/* The timer thread's wakeup measures its timeouts on the monotonic clock, so that a change of the
 * wall clock cannot delay a timer. Linux sets the clock of the condition variable (which is then
 * not statically initialized); macOS waits for a relative time. */
static inline void tzr_timer_cond_init(tzr_cond *c) {
#if defined(__linux__)
    pthread_condattr_t attr;
    pthread_condattr_init(&attr);
    pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    pthread_cond_init(c, &attr);
    pthread_condattr_destroy(&attr);
#else
    (void)c;
#endif
}
/* Waits at most `ns` nanoseconds (at most one day; the caller looks at the clock again), or until
 * signalled when ns < 0. */
static inline void tzr_cond_wait_for(tzr_cond *c, tzr_mutex *m, int64_t ns) {
    if (ns < 0) {
        pthread_cond_wait(c, m);
        return;
    }
    const int64_t day = 86400 * (int64_t)1000000000;
    if (ns > day) ns = day; /* the deadline of a saturated sleep would overflow the sum below */
#if defined(__APPLE__)
    struct timespec relative = {(time_t)(ns / 1000000000), (long)(ns % 1000000000)};
    pthread_cond_timedwait_relative_np(c, m, &relative);
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    int64_t abs = (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec + ns;
    ts.tv_sec = abs / 1000000000;
    ts.tv_nsec = abs % 1000000000;
    pthread_cond_timedwait(c, m, &ts);
#endif
}

typedef pthread_once_t tzr_once;
#define TZR_ONCE_INIT PTHREAD_ONCE_INIT
static inline void tzr_run_once(tzr_once *once, void (*initialize)(void)) { pthread_once(once, initialize); }

static inline void tzr_os_yield(void) { sched_yield(); }
static inline long tzr_online_cpus(void) { return sysconf(_SC_NPROCESSORS_ONLN); }
static inline size_t tzr_page_size(void) { return (size_t)sysconf(_SC_PAGESIZE); }

/* Starts a detached thread whose stack is `stack` bytes (0: the default). */
static void tzr_thread_start(void *(*run)(void *), void *arg, size_t stack, const char *failure) {
    pthread_t thread;
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    if (stack) pthread_attr_setstacksize(&attr, stack);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    if (pthread_create(&thread, &attr, run, arg) != 0) tzr_fatal(failure);
    pthread_attr_destroy(&attr);
}

/* ---------------------------------------------------------------- locks */

/* tzr_lock: 8 bytes, all-zero is unlocked, unlocked by the thread that locked it (R1). It is the only
 * kind of lock that tzr_park may release on g0 (R4). Under TSan it is a plain atomic spin lock, so
 * that TSan, which treats each stack as its own thread, sees acquire/release instead of a mutex
 * that one "thread" locks and another unlocks. */
#if defined(TZR_TSAN)
typedef struct { _Atomic uint32_t word; uint32_t pad; } tzr_lock;
static void tzr_lock_acquire(tzr_lock *l) {
    uint32_t c = 0;
    while (!atomic_compare_exchange_weak_explicit(&l->word, &c, 1, memory_order_acquire, memory_order_relaxed)) {
        c = 0;
        sched_yield();
    }
}
static void tzr_lock_release(tzr_lock *l) { atomic_store_explicit(&l->word, 0, memory_order_release); }
#elif defined(__APPLE__)
typedef struct { os_unfair_lock lock; uint32_t pad; } tzr_lock;
static void tzr_lock_acquire(tzr_lock *l) { os_unfair_lock_lock(&l->lock); }
static void tzr_lock_release(tzr_lock *l) { os_unfair_lock_unlock(&l->lock); }
#else
typedef struct { _Atomic uint32_t word; uint32_t pad; } tzr_lock;
static void tzr_lock_acquire(tzr_lock *l) {
    uint32_t c = 0;
    if (atomic_compare_exchange_strong_explicit(&l->word, &c, 1, memory_order_acquire, memory_order_relaxed)) return;
    for (int spin = 0; spin < 64; spin++) {
        c = 0;
        if (atomic_load_explicit(&l->word, memory_order_relaxed) == 0
            && atomic_compare_exchange_weak_explicit(&l->word, &c, 1, memory_order_acquire, memory_order_relaxed)) return;
#if defined(__x86_64__)
        __builtin_ia32_pause();
#else
        __asm__ volatile("yield");
#endif
    }
    while (atomic_exchange_explicit(&l->word, 2, memory_order_acquire) != 0)
        syscall(SYS_futex, &l->word, FUTEX_WAIT_PRIVATE, 2, NULL, NULL, 0);
}
static void tzr_lock_release(tzr_lock *l) {
    if (atomic_exchange_explicit(&l->word, 0, memory_order_release) == 2)
        syscall(SYS_futex, &l->word, FUTEX_WAKE_PRIVATE, 1, NULL, NULL, 0);
}
#endif

/* tzr_note: a one-shot wakeup for an OS thread (an idle M, a parked pseudo-G). */
typedef struct {
    pthread_mutex_t mutex;
    pthread_cond_t cond;
    int set;
} tzr_note;

static void tzr_note_init(tzr_note *n) {
    pthread_mutex_init(&n->mutex, NULL);
    pthread_cond_init(&n->cond, NULL);
    n->set = 0;
}
static void tzr_note_wake(tzr_note *n) {
    pthread_mutex_lock(&n->mutex);
    n->set = 1;
    pthread_cond_signal(&n->cond);
    pthread_mutex_unlock(&n->mutex);
}
static void tzr_note_sleep(tzr_note *n) {
    pthread_mutex_lock(&n->mutex);
    while (!n->set) pthread_cond_wait(&n->cond, &n->mutex);
    n->set = 0;
    pthread_mutex_unlock(&n->mutex);
}
static inline void tzr_note_destroy(tzr_note *n) {
    pthread_mutex_destroy(&n->mutex);
    pthread_cond_destroy(&n->cond);
}

static int64_t tzr_nanotime(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

/* ---------------------------------------------------------------- context switch */

/* void tzr_switch(void **save_sp, void *load_sp): pushes the callee-saved registers, stores sp in
 * *save_sp, loads load_sp, pops the registers saved there and returns into that context. */
#if defined(__aarch64__)
#if defined(__APPLE__)
#define TZR_SYM(name) "_" #name
#else
#define TZR_SYM(name) #name
#endif
__attribute__((naked, noinline)) static void tzr_switch(void **save_sp, void *load_sp) {
    /* FPCR (rounding mode, exception traps) and FPSR (exception flags) are part of each context;
     * they are written back only when they differ, because writing them can stall. */
    __asm__ volatile(
        "sub sp, sp, #176\n"
        "stp d8, d9, [sp, #0]\n"
        "stp d10, d11, [sp, #16]\n"
        "stp d12, d13, [sp, #32]\n"
        "stp d14, d15, [sp, #48]\n"
        "stp x19, x20, [sp, #64]\n"
        "stp x21, x22, [sp, #80]\n"
        "stp x23, x24, [sp, #96]\n"
        "stp x25, x26, [sp, #112]\n"
        "stp x27, x28, [sp, #128]\n"
        "stp x29, x30, [sp, #144]\n"
        "mrs x9, fpcr\n"
        "mrs x10, fpsr\n"
        "stp x9, x10, [sp, #160]\n"
        "mov x9, sp\n"
        "str x9, [x0]\n"
        "mov sp, x1\n"
        "ldp d8, d9, [sp, #0]\n"
        "ldp d10, d11, [sp, #16]\n"
        "ldp d12, d13, [sp, #32]\n"
        "ldp d14, d15, [sp, #48]\n"
        "ldp x19, x20, [sp, #64]\n"
        "ldp x21, x22, [sp, #80]\n"
        "ldp x23, x24, [sp, #96]\n"
        "ldp x25, x26, [sp, #112]\n"
        "ldp x27, x28, [sp, #128]\n"
        "ldp x29, x30, [sp, #144]\n"
        "ldp x9, x10, [sp, #160]\n"
        "mrs x11, fpcr\n"
        "cmp x9, x11\n"
        "b.eq 1f\n"
        "msr fpcr, x9\n"
        "1:\n"
        "mrs x11, fpsr\n"
        "cmp x10, x11\n"
        "b.eq 2f\n"
        "msr fpsr, x10\n"
        "2:\n"
        "add sp, sp, #176\n"
        "ret\n");
}
#define TZR_FRAME_BYTES 176
static void *tzr_initial_frame(char *top, void (*start)(void)) {
    uint64_t *frame = (uint64_t *)(top - TZR_FRAME_BYTES);
    memset(frame, 0, TZR_FRAME_BYTES);
    frame[18] = 0;                        /* x29: ends the frame-pointer chain */
    frame[19] = (uint64_t)(uintptr_t)start; /* x30: where the first switch returns */
    frame[20] = 0;                        /* FPCR: round to nearest, no traps */
    frame[21] = 0;                        /* FPSR: no exception flag */
    return frame;
}
#else /* x86-64 System V */
__attribute__((naked, noinline)) static void tzr_switch(void **save_sp, void *load_sp) {
    __asm__ volatile(
        "pushq %rbp\n"
        "pushq %rbx\n"
        "pushq %r12\n"
        "pushq %r13\n"
        "pushq %r14\n"
        "pushq %r15\n"
        /* MXCSR and the x87 environment (control, status and tag words): rounding, masks and the
         * exception flags of each context stay its own */
        "subq $40, %rsp\n"
        "stmxcsr (%rsp)\n"
        "fnstenv 4(%rsp)\n"
        "movq %rsp, (%rdi)\n"
        "movq %rsi, %rsp\n"
        "ldmxcsr (%rsp)\n"
        "fldenv 4(%rsp)\n"
        "addq $40, %rsp\n"
        "popq %r15\n"
        "popq %r14\n"
        "popq %r13\n"
        "popq %r12\n"
        "popq %rbx\n"
        "popq %rbp\n"
        "ret\n");
}
static void *tzr_initial_frame(char *top, void (*start)(void)) {
    /* After `ret` the start function sees rsp = top - 8, as if it had been called. */
    uint64_t *slot = (uint64_t *)(top - 16);
    slot[1] = 0;                              /* fake return address of `start` */
    slot[0] = (uint64_t)(uintptr_t)start;     /* popped by ret */
    uint64_t *frame = slot - 11;
    memset(frame, 0, 11 * sizeof(uint64_t));  /* the environments, then r15 r14 r13 r12 rbx rbp = 0 */
    /* The default MXCSR, then the x87 environment of fninit: control 0x037F, status 0, every
     * register empty (tag 0xFFFF). */
    uint32_t defaults[4] = {0x1F80u, 0x037Fu, 0u, 0xFFFFu};
    memcpy(frame, defaults, sizeof defaults);
    return frame;
}
#endif

/* g0 -> G and G -> g0 (tzroutine-windows.h switches fibers instead). */
#define TZR_TO_G(m, g) tzr_switch(&(m)->g0_sp, (g)->sp)
#define TZR_TO_G0(m, g) tzr_switch(&(g)->sp, (m)->g0_sp)
#endif /* !_WIN32 */

/* ---------------------------------------------------------------- structures */

enum { TZR_G_IDLE, TZR_G_RUNNABLE, TZR_G_RUNNING, TZR_G_WAITING, TZR_G_DEAD };
enum { TZR_KIND_ROUTINE, TZR_KIND_THREAD };
/* A P runs Gs (RUNNING), is in the idle list (IDLE), or belongs to an M in a blocking call
 * (SYSCALL, TZ08), which sysmon may take it from with a compare-exchange to IDLE. */
enum { TZR_P_RUNNING, TZR_P_SYSCALL, TZR_P_IDLE };

typedef struct tzr_g tzr_g;
typedef struct tzr_m tzr_m;
typedef struct tzr_p tzr_p;
typedef struct tzr_sudog tzr_sudog;
typedef struct tzr_chan tzr_chan;

typedef struct tzr_timer tzr_timer;
typedef struct tzr_netwait tzr_netwait;

typedef struct tzr_scope {
    tzr_lock lock;
    int64_t live;  /* tzroutines spawned in this scope that have not finished */
    tzr_g *waiter;  /* the G waiting in tsuzuri_tz_scope_leave */
    struct tzr_scope *outer; /* the thread's scope before tsuzuri_tz_scope_enter */
    struct tzr_scope *boundary; /* the boundary whose end stops the timers made in this scope (TZ05) */
    tzr_timer *timers; /* the timers listed in this boundary (tzr_timers.lock) */
} tzr_scope;

#if !defined(_WIN32)
typedef struct tzr_slab tzr_slab;
#endif

struct tzr_g {
    void *sp;
    void (*code)(void *);
    void *env;
    char *stack;        /* mapping: guard + usable stack; NULL for a pseudo-G */
    size_t stack_size;  /* usable bytes above the guard (Windows: fiber reservation) */
    size_t guard_size;  /* guard bytes at `stack` (POSIX); 0 on Windows / pseudo-G */
    uint8_t stack_class;
    uint8_t on_main;    /* pseudo-G only: 1 on the process main thread on Apple (GB37) */
    _Atomic int status;
    int kind;
    tzr_g *link;        /* run queue, free list */
    tzr_g *all_next;    /* allgs */
    tzr_g *all_prev;
    tzr_scope *scope;       /* the scope this G is counted in (NULL for a pseudo-G) */
    tzr_scope *spawn_scope; /* where tsuzuri_tz_go counts children (NULL: scope, or the root) */
    uint64_t id;
    const char *wait_reason;
    tzr_note note;      /* a pseudo-G's, or a locked G's (note_ready) */
    int note_ready;     /* a G's note has been initialized (the first lock, TZ08) */
    int host_depth;     /* pseudo-G only: active boundaries and callbacks on this thread (W12) */
    int outside;        /* pseudo-G only: 1 while outside every entry and not counted in npseudo_running */
    int doomed;        /* pseudo-G only: woken by the deadlock detector */
    uint64_t rand;
    tzr_sudog *param;   /* the sudog that completed this G's wait */
    _Atomic uint32_t select_done;
    uintptr_t *held;    /* the locks that it holds, in the order taken (TZ06), with their kinds */
    uint32_t held_count, held_capacity;
    tzr_m *lockedm;     /* the M that it stays on (TZ08: a callback, Routine.with_locked_thread) */
    uint32_t locks;     /* how many locks to its M it holds; the last unlock lets it move */
#if !defined(_WIN32)
    tzr_slab *slab;     /* 2 MiB slab owning this small/medium stack slot, or NULL */
    uint32_t slab_slot;
#endif
#if defined(TZR_TSAN)
    void *tsan_fiber;
#endif
#if defined(_WIN32)
    void *fiber;            /* the G's stack and registers; kept with the G for the next spawn */
    int fiber_guaranteed;   /* 1 once SetThreadStackGuarantee ran on this G's fiber (W28) */
#endif
};

typedef struct {
    int64_t when;
    void *pd;
    uint64_t seq;
    int32_t dir;
    int32_t pad;
} tzr_ptimer_entry;

struct tzr_p {
    int id;
    _Atomic uint32_t head;
    _Atomic uint32_t tail;
    _Atomic(tzr_g *) runq[TZR_RUNQ];
    _Atomic(tzr_g *) runnext;
    tzr_p *link;
    _Atomic uint32_t schedtick;    /* one more at each G that the P starts (the owner writes, sysmon reads) */
    uint32_t runnext_streak; /* owner only: tzr_runqget's takes from runnext in a row */
    tzr_g *gfree[TZR_STACK_CLASSES];
    int gfree_count[TZR_STACK_CLASSES];
    _Atomic int status;            /* TZR_P_* */
    _Atomic uint32_t syscall_tick; /* one more at each blocking call (TZ08) */
    uint32_t sysmon_tick;          /* sysmon only: syscall_tick when it last looked */
    int64_t sysmon_when;           /* sysmon only: when it first saw that call */
    _Atomic(tzr_m *) runm;         /* the M that runs a G on this P now, or NULL (TZ10) */
    _Atomic int preempt;           /* 1: sysmon asked the G that runs here to yield (TZ10) */
    uint32_t seen_tick;            /* sysmon only: schedtick when it last looked (TZ10) */
    int64_t seen_at;               /* sysmon only: when it first saw that tick */
    _Atomic uintptr_t run_lo;      /* the usable stack of the G that runs here (TZ10 Phase 2) */
    _Atomic uintptr_t run_hi;
    _Atomic int async_armed;       /* 1: sysmon signalled the M of this P's G (TZ10 Phase 2) */
    tzr_lock timers_lock;          /* guards net_timers 4-ary min-heap on this P (PR26) */
    tzr_ptimer_entry *net_timers;
    size_t net_timers_count;
    size_t net_timers_cap;
    _Atomic size_t net_timers_deleted; /* lazy deletion count for compaction */
    _Atomic int64_t net_timer0_when;   /* earliest deadline on this P, or -1 when empty */
};

struct tzr_m {
    void *g0_sp;
    tzr_g *curg;
    tzr_p *p;
    tzr_p *nextp;
    tzr_note park;
    tzr_m *link;
    int spinning;
    int pwait_urgent;  /* 1 while queued at the front of pwait for a callback entry (W29) */
    int syscall_depth; /* the nesting of tsuzuri_tz_blocking_enter (TZ08) */
    tzr_p *oldp;   /* the P that it had before its blocking call */
    void (*after)(tzr_m *, tzr_g *);
    void (*after_unlock)(void *);
    void *after_arg;
    uint64_t rand;
#if defined(TZR_TSAN)
    void *tsan_g0;
#endif
#if defined(_WIN32)
    void *g0_fiber;
#endif
#if defined(TZR_ASAN)
    const void *g0_bottom; /* the bounds of this M's own stack, for ASan's switches */
    size_t g0_size;
#endif
#if defined(TZR_ASYNC)
    pthread_t thread;               /* where sysmon sends its signal (TZ10 Phase 2) */
    _Atomic(void *) async_resume;   /* the frame that this M's G resumes from, while it does */
#endif
#if defined(TZR_ASYNC) || defined(TZR_TEST_INTROSPECTION)
    _Atomic(tzr_m *) all_next;      /* every M, for the signal handler (and a test's report, TZ16) */
#endif
#if defined(TZR_ASYNC)
    _Atomic int async_kicks;        /* sysmon's SIGURGs to this M that its handler has not taken */
    _Atomic int async_ready;        /* its alternate signal stack is in place: sysmon may signal it */
    _Atomic int async_gate;         /* 1 in a blocking call: sysmon sends it nothing */
    _Atomic int async_self;         /* the SIGURG that tzr_async_entry sends itself is on its way */
#endif
};

static struct {
    tzr_mutex lock;
    tzr_once once;
    tzr_g *runq_head, *runq_tail;
    _Atomic int64_t runq_size;
    tzr_p *pidle;
    _Atomic int npidle;
    tzr_m *midle;
    int nmidle;
    tzr_m *pwait, *pwait_tail;    /* Ms back from a blocking call, waiting for a P (first in, first out) */
    _Atomic int npwait;           /* their number, read without the lock by the scheduling loop */
    _Atomic int npwait_urgent;    /* callback Ms at the front of pwait that preempt without the 10 ms wait (W29) */
    _Atomic int nmsys;            /* Ms in a blocking call that let sysmon take their P (TZ08) */
    int nmlocked;                 /* Ms asleep while their locked G waits (TZ08) */
    int mcount;
    _Atomic int nmspinning;
    _Atomic int nparkspin;        /* Ms in short pre-park pause-spin (PR46: bounded to < nprocs / 2) */
    tzr_p *allp[TZR_MAXPROCS];
    int nprocs;
    _Atomic int64_t ngoroutines;  /* spawned tzroutines that have not finished */
    int npseudo_running;          /* pseudo-Gs that are not parked or idle */
    int npseudo_parked;
    _Atomic int64_t ntimers;      /* timers that will still fire */
    _Atomic int64_t nnetwait;     /* Gs waiting for a socket in the netpoller (TZ08) */
    _Atomic int local_cached[TZR_STACK_CLASSES]; /* finished Gs in the Ps' per-class lists (at most TZR_LOCAL_CACHE each) */
    _Atomic uint64_t next_id;
    tzr_g *allgs;                  /* every G with a stack, for the deadlock report */
    tzr_lock allgs_lock;
    tzr_g *gfree[TZR_STACK_CLASSES]; /* finished Gs per stack size class */
    _Atomic int gfree_count[TZR_STACK_CLASSES];
    tzr_lock gfree_lock[TZR_STACK_CLASSES];
    size_t page_size;
    size_t stack_size;
    size_t class_usable[TZR_STACK_CLASSES];
    size_t class_guard[TZR_STACK_CLASSES];
    int stack_overridden;          /* 1 when TSUZURI_TZROUTINE_STACK_KIB overrides class selection */
    int deadlocked;
#if !defined(_WIN32)
    tzr_slab *slabs_partial[TZR_STACK_CLASSES];
    int empty_slabs[TZR_STACK_CLASSES];
    tzr_lock slab_lock[TZR_STACK_CLASSES];
#endif
#if defined(TZR_TEST_INTROSPECTION)
    _Atomic uint64_t spawns_by_class[TZR_STACK_CLASSES];
    _Atomic uint64_t stack_maps[TZR_STACK_CLASSES];
    _Atomic uint64_t stack_unmaps[TZR_STACK_CLASSES];
#endif
#if defined(TZR_ASYNC) || defined(TZR_TEST_INTROSPECTION)
    /* Every M (never freed), newest first. With TZR_ASYNC an M is listed once its thread is known
     * (TZ10 Phase 2). TZR_TEST_INTROSPECTION, which only tests/tzroutine_runtime.c defines, gives the
     * builds without TZR_ASYNC (Windows, ThreadSanitizer) the list too, from the M's creation, so
     * that a failed check can print every M (TZ16); no build has two lists. */
    _Atomic(tzr_m *) allm;
#endif
} tzr_sched = {.lock = TZR_MUTEX_INIT, .once = TZR_ONCE_INIT};

static _Thread_local tzr_m *tzr_tls_m;
static _Thread_local tzr_g *tzr_tls_pseudo;

/* R2: every TLS read goes through these noinline functions. */
static TZR_NOINLINE tzr_m *tzr_this_m(void) { return tzr_tls_m; }

/* errno around a yield, after which the G may run on another thread (R2): glibc declares
 * __errno_location const, so the compiler may keep the slot that it found before the yield and write
 * the old thread's errno. Each access is a call that finds the slot of the thread it runs on. */
static TZR_NOINLINE int tzr_errno_get(void) { return errno; }
static TZR_NOINLINE void tzr_errno_set(int value) { errno = value; }

static uint64_t tzr_rand(uint64_t *state) {
    /* xorshift64*; the state is never zero */
    uint64_t x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    return x * 0x2545F4914F6CDD1DULL;
}

static void tzr_start(void);
static tzr_g *tzr_pseudo(void);

/* The G of the calling code: the G of the M, or the pseudo-G of a thread that is not an M. */
static TZR_NOINLINE tzr_g *tzr_current(void) {
    tzr_m *m = tzr_this_m();
    if (m != NULL && m->curg != NULL) return m->curg;
    return tzr_pseudo();
}

/* ---------------------------------------------------------------- stacks */

static inline int tzr_global_cache_limit(int cls) {
    if (cls == TZR_CLASS_SMALL) return TZR_STACK_CACHE_C0;
    if (cls == TZR_CLASS_MEDIUM) return TZR_STACK_CACHE_C1;
    return TZR_STACK_CACHE;
}

static inline int tzr_select_class(uint64_t min_stack_bytes) {
    if (min_stack_bytes == 0 || tzr_sched.stack_overridden) return TZR_CLASS_DEFAULT;
    if (min_stack_bytes <= tzr_sched.class_usable[TZR_CLASS_SMALL]) return TZR_CLASS_SMALL;
    if (min_stack_bytes <= tzr_sched.class_usable[TZR_CLASS_MEDIUM]) return TZR_CLASS_MEDIUM;
    return TZR_CLASS_DEFAULT;
}

#if !defined(_WIN32)
/* PM13: 2 MiB slabs carve multiple Class 0 (64 KiB slot: 16 KiB guard + 48 KiB usable -> 32 slots)
 * and Class 1 (256 KiB slot: 128 KiB guard + 128 KiB usable -> 8 slots, GB08) stacks from a single
 * anonymous mapping, setting each slot's PROT_NONE guard once on first use. */
struct tzr_slab {
    char *base;
    size_t map_bytes;
    size_t slot_bytes;
    uint32_t total_slots;
    uint32_t next_uninit;
    uint32_t in_use;
    int listed;
    uint64_t free_mask;
    uint64_t guarded_mask;
    tzr_slab *prev;
    tzr_slab *next;
};

static inline int tzr_use_slab(int cls) {
    if (TZR_IS_SANITIZED || cls == TZR_CLASS_DEFAULT) return 0;
    size_t slot_bytes = tzr_sched.class_guard[cls] + tzr_sched.class_usable[cls];
    return slot_bytes > 0 && TZR_SLAB_BYTES / slot_bytes >= 8;
}

static void tzr_slab_link(int cls, tzr_slab *slab) {
    if (slab->listed) return;
    slab->prev = NULL;
    slab->next = tzr_sched.slabs_partial[cls];
    if (tzr_sched.slabs_partial[cls] != NULL) tzr_sched.slabs_partial[cls]->prev = slab;
    tzr_sched.slabs_partial[cls] = slab;
    slab->listed = 1;
}

static void tzr_slab_unlink(int cls, tzr_slab *slab) {
    if (!slab->listed) return;
    if (slab->prev != NULL) slab->prev->next = slab->next;
    else tzr_sched.slabs_partial[cls] = slab->next;
    if (slab->next != NULL) slab->next->prev = slab->prev;
    slab->prev = slab->next = NULL;
    slab->listed = 0;
}

static void tzr_slab_free(int cls, tzr_slab *slab, uint32_t slot) {
    tzr_lock_acquire(&tzr_sched.slab_lock[cls]);
    slab->free_mask |= 1ULL << slot;
    if (--slab->in_use == 0) {
        if (tzr_sched.empty_slabs[cls] >= TZR_MAX_EMPTY_SLABS) {
            tzr_slab_unlink(cls, slab);
            tzr_lock_release(&tzr_sched.slab_lock[cls]);
            munmap(slab->base, slab->map_bytes);
            free(slab);
#if defined(TZR_TEST_INTROSPECTION)
            atomic_fetch_add_explicit(&tzr_sched.stack_unmaps[cls], 1, memory_order_relaxed);
#endif
            return;
        }
        tzr_sched.empty_slabs[cls]++;
    }
    tzr_slab_link(cls, slab);
    tzr_lock_release(&tzr_sched.slab_lock[cls]);
}

static char *tzr_slab_alloc(int cls, tzr_slab **out_slab, uint32_t *out_slot) {
    size_t guard = tzr_sched.class_guard[cls];
    tzr_lock_acquire(&tzr_sched.slab_lock[cls]);
    tzr_slab *slab = tzr_sched.slabs_partial[cls];
    if (slab != NULL) {
        if (slab->in_use == 0) tzr_sched.empty_slabs[cls]--;
        uint32_t slot;
        int need_guard = 0;
        if (slab->free_mask != 0) {
            slot = (uint32_t)__builtin_ctzll(slab->free_mask);
            slab->free_mask &= ~(1ULL << slot);
            need_guard = (slab->guarded_mask & (1ULL << slot)) == 0;
        } else {
            slot = slab->next_uninit++;
            need_guard = 1;
        }
        if (!need_guard) slab->guarded_mask |= 1ULL << slot;
        slab->in_use++;
        if (slab->free_mask == 0 && slab->next_uninit == slab->total_slots) tzr_slab_unlink(cls, slab);
        char *addr = slab->base + (size_t)slot * slab->slot_bytes;
        tzr_lock_release(&tzr_sched.slab_lock[cls]);
        if (need_guard) {
            if (mprotect(addr, guard, PROT_NONE) != 0) {
                tzr_slab_free(cls, slab, slot);
                return NULL;
            }
            tzr_lock_acquire(&tzr_sched.slab_lock[cls]);
            slab->guarded_mask |= 1ULL << slot;
            tzr_lock_release(&tzr_sched.slab_lock[cls]);
        }
        *out_slab = slab;
        *out_slot = slot;
        return addr;
    }
    tzr_lock_release(&tzr_sched.slab_lock[cls]);

    size_t slot_bytes = guard + tzr_sched.class_usable[cls];
    uint32_t total_slots = (uint32_t)(TZR_SLAB_BYTES / slot_bytes);
    if (total_slots > 64) total_slots = 64;
    size_t map_bytes = (size_t)total_slots * slot_bytes;
    slab = calloc(1, sizeof *slab);
    if (slab == NULL) return NULL;
    void *map = mmap(NULL, map_bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (map == MAP_FAILED) {
        free(slab);
        return NULL;
    }
    if (mprotect(map, guard, PROT_NONE) != 0) {
        munmap(map, map_bytes);
        free(slab);
        return NULL;
    }
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_sched.stack_maps[cls], 1, memory_order_relaxed);
#endif
    slab->base = map;
    slab->map_bytes = map_bytes;
    slab->slot_bytes = slot_bytes;
    slab->total_slots = total_slots;
    slab->next_uninit = 1;
    slab->in_use = 1;
    slab->guarded_mask = 1ULL;
    if (total_slots > 1) {
        tzr_lock_acquire(&tzr_sched.slab_lock[cls]);
        tzr_slab_link(cls, slab);
        tzr_lock_release(&tzr_sched.slab_lock[cls]);
    }
    *out_slab = slab;
    *out_slot = 0;
    return slab->base;
}

/* A standalone stack is one private mapping: `guard` bytes of PROT_NONE at the low end, then `size`
 * usable bytes. The OS commits pages only when they are touched. The compiler builds generated IR
 * of a program that spawns with stack probes (TZ02), while C runtime code is compiled without them,
 * so each class's guard must exceed the largest C runtime frame callable on that class (GB08). */
static char *tzr_stack_map(int cls, size_t guard, size_t size) {
    size_t total = guard + size;
    void *map = mmap(NULL, total, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (map == MAP_FAILED) return NULL;
    if (mprotect(map, guard, PROT_NONE) != 0) {
        munmap(map, total);
        return NULL;
    }
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_sched.stack_maps[cls], 1, memory_order_relaxed);
#else
    (void)cls;
#endif
    return map;
}

/* Gives the touched pages of a cached stack back to the OS, except the top 16 KiB (or one page). */
static void tzr_stack_trim(tzr_g *g) {
    size_t keep = tzr_sched.page_size > 16 * 1024 ? tzr_sched.page_size : 16 * 1024;
    if (g->stack_size > keep) {
#if defined(__APPLE__)
        madvise(g->stack + g->guard_size, g->stack_size - keep, MADV_FREE);
#else
        madvise(g->stack + g->guard_size, g->stack_size - keep, MADV_DONTNEED);
#endif
    }
}
#else
/* A fiber's stack belongs to the OS, which commits it as it grows (tzroutine-windows.h). */
static void tzr_stack_trim(tzr_g *g) { (void)g; }
#endif

/* Whether a fault at `address` hit the guard of the tzroutine that this thread is running. Called
 * by the SIGSEGV/SIGBUS handler of src/runtime/stack.c on the faulting thread's alternate stack:
 * it reads only this thread's M and the G's fixed fields, so it is async-signal-safe. */
TZR_API int32_t tsuzuri_tz_stack_guard_hit(uintptr_t address) {
    tzr_m *m = tzr_tls_m;
    tzr_g *g = m ? m->curg : NULL;
    if (g == NULL || g->stack == NULL) return 0;
    uintptr_t low = (uintptr_t)g->stack;
    return address >= low && address < low + g->guard_size + 4096;
}

/* ---------------------------------------------------------------- run queues */

/* The local run queue is a ring that only its P's M pushes to (tail) and that thieves pop from
 * (head, with CAS); see Go's runqput/runqget/runqsteal for the same design. */
static void tzr_globrunqput(tzr_g *g) {
    g->link = NULL;
    if (tzr_sched.runq_tail) tzr_sched.runq_tail->link = g;
    else tzr_sched.runq_head = g;
    tzr_sched.runq_tail = g;
    atomic_fetch_add(&tzr_sched.runq_size, 1);
}

static tzr_g *tzr_globrunqget(tzr_p *p, int max);

static void tzr_runqput_slow(tzr_p *p, tzr_g *g, uint32_t head, uint32_t tail) {
    tzr_g *batch[TZR_RUNQ / 2 + 1];
    uint32_t n = (tail - head) / 2;
    for (uint32_t i = 0; i < n; i++) batch[i] = atomic_load_explicit(&p->runq[(head + i) % TZR_RUNQ], memory_order_relaxed);
    if (!atomic_compare_exchange_strong_explicit(&p->head, &head, head + n, memory_order_acq_rel, memory_order_relaxed)) {
        /* a thief took some; the ring has room now */
        uint32_t t = atomic_load_explicit(&p->tail, memory_order_relaxed);
        atomic_store_explicit(&p->runq[t % TZR_RUNQ], g, memory_order_relaxed);
        atomic_store_explicit(&p->tail, t + 1, memory_order_release);
        return;
    }
    batch[n] = g;
    tzr_mutex_lock(&tzr_sched.lock);
    for (uint32_t i = 0; i <= n; i++) tzr_globrunqput(batch[i]);
    tzr_mutex_unlock(&tzr_sched.lock);
}

static void tzr_runqput(tzr_p *p, tzr_g *g, int next) {
    if (next) {
        g = atomic_exchange_explicit(&p->runnext, g, memory_order_acq_rel);
        if (g == NULL) return;
    }
    uint32_t head = atomic_load_explicit(&p->head, memory_order_acquire);
    uint32_t tail = atomic_load_explicit(&p->tail, memory_order_relaxed);
    if (tail - head < TZR_RUNQ) {
        atomic_store_explicit(&p->runq[tail % TZR_RUNQ], g, memory_order_relaxed);
        atomic_store_explicit(&p->tail, tail + 1, memory_order_release);
        return;
    }
    tzr_runqput_slow(p, g, head, tail);
}

static tzr_g *tzr_runnext_take(tzr_p *p) {
    tzr_g *next = atomic_load_explicit(&p->runnext, memory_order_relaxed);
    if (next != NULL && atomic_compare_exchange_strong_explicit(&p->runnext, &next, NULL, memory_order_acq_rel, memory_order_relaxed))
        return next;
    return NULL;
}

/* runnext first, but after TZR_RUNNEXT_TURNS takes in a row the ring goes first once: two routines
 * that keep waking each other into runnext (a rendezvous on one P) cannot starve the ring. */
static tzr_g *tzr_runqget(tzr_p *p) {
    tzr_g *next;
    if (p->runnext_streak < TZR_RUNNEXT_TURNS && (next = tzr_runnext_take(p))) {
        p->runnext_streak++;
        return next;
    }
    p->runnext_streak = 0;
    for (;;) {
        uint32_t head = atomic_load_explicit(&p->head, memory_order_acquire);
        uint32_t tail = atomic_load_explicit(&p->tail, memory_order_relaxed);
        if (tail == head) break;
        tzr_g *g = atomic_load_explicit(&p->runq[head % TZR_RUNQ], memory_order_relaxed);
        if (atomic_compare_exchange_weak_explicit(&p->head, &head, head + 1, memory_order_acq_rel, memory_order_relaxed)) return g;
    }
    return tzr_runnext_take(p); /* the ring was empty */
}

static int tzr_runq_empty(tzr_p *p) {
    uint32_t head = atomic_load_explicit(&p->head, memory_order_acquire);
    uint32_t tail = atomic_load_explicit(&p->tail, memory_order_acquire);
    return head == tail && atomic_load_explicit(&p->runnext, memory_order_acquire) == NULL;
}

/* Moves about half of victim's queue to p's queue and returns one G. */
static tzr_g *tzr_runqsteal(tzr_p *p, tzr_p *victim, int steal_next) {
    tzr_g *batch[TZR_RUNQ / 2];
    uint32_t n;
    for (;;) {
        uint32_t head = atomic_load_explicit(&victim->head, memory_order_acquire);
        uint32_t tail = atomic_load_explicit(&victim->tail, memory_order_acquire);
        n = tail - head;
        n = n - n / 2;
        if (n == 0) {
            if (steal_next) {
                tzr_g *next = atomic_load_explicit(&victim->runnext, memory_order_relaxed);
                if (next != NULL && atomic_compare_exchange_strong_explicit(&victim->runnext, &next, NULL, memory_order_acq_rel, memory_order_relaxed))
                    return next;
            }
            return NULL;
        }
        if (n > TZR_RUNQ / 2) continue; /* inconsistent snapshot */
        for (uint32_t i = 0; i < n; i++) batch[i] = atomic_load_explicit(&victim->runq[(head + i) % TZR_RUNQ], memory_order_relaxed);
        if (atomic_compare_exchange_weak_explicit(&victim->head, &head, head + n, memory_order_acq_rel, memory_order_relaxed)) break;
    }
    tzr_g *g = batch[--n];
    if (n == 0) return g;
    uint32_t tail = atomic_load_explicit(&p->tail, memory_order_relaxed);
    for (uint32_t i = 0; i < n; i++) atomic_store_explicit(&p->runq[(tail + i) % TZR_RUNQ], batch[i], memory_order_relaxed);
    atomic_store_explicit(&p->tail, tail + n, memory_order_release);
    return g;
}

static tzr_g *tzr_globrunqget(tzr_p *p, int max) {
    /* tzr_sched.lock held */
    int64_t size = atomic_load(&tzr_sched.runq_size);
    if (size == 0) return NULL;
    int64_t n = size / tzr_sched.nprocs + 1;
    if (n > size) n = size;
    if (max > 0 && n > max) n = max;
    if (n > TZR_RUNQ / 2) n = TZR_RUNQ / 2;
    tzr_g *g = tzr_sched.runq_head;
    tzr_sched.runq_head = g->link;
    if (tzr_sched.runq_head == NULL) tzr_sched.runq_tail = NULL;
    atomic_fetch_sub(&tzr_sched.runq_size, n);
    for (int64_t i = 1; i < n; i++) {
        tzr_g *more = tzr_sched.runq_head;
        tzr_sched.runq_head = more->link;
        if (tzr_sched.runq_head == NULL) tzr_sched.runq_tail = NULL;
        tzr_runqput(p, more, 0);
    }
    return g;
}

/* ---------------------------------------------------------------- Ps and Ms */

static void tzr_sysmon_kick(void);

static tzr_p *tzr_pidleget(void) {
    tzr_p *p = tzr_sched.pidle;
    if (p) {
        tzr_sched.pidle = p->link;
        atomic_fetch_sub(&tzr_sched.npidle, 1);
        tzr_sysmon_kick(); /* a P runs again: sysmon watches it */
    }
    return p;
}

/* The Ms that wait for a P, served in the order they came (tzr_sched.lock held): an M that waits
 * again after a turn goes behind the others. */
static void tzr_pwait_push(tzr_m *m) {
    m->pwait_urgent = 0;
    m->link = NULL;
    if (tzr_sched.pwait_tail != NULL) tzr_sched.pwait_tail->link = m;
    else tzr_sched.pwait = m;
    tzr_sched.pwait_tail = m;
    atomic_fetch_add(&tzr_sched.npwait, 1);
}

/* W29: places a callback M ahead of ordinary blocking-exit waiters (in arrival order among urgent
 * callbacks) under tzr_sched.lock, so UI / host callbacks reclaim a P first. */
static void tzr_pwait_push_urgent(tzr_m *m) {
    m->pwait_urgent = 1;
    tzr_m **slot = &tzr_sched.pwait;
    while (*slot != NULL && (*slot)->pwait_urgent) slot = &(*slot)->link;
    m->link = *slot;
    *slot = m;
    if (m->link == NULL) tzr_sched.pwait_tail = m;
    atomic_fetch_add(&tzr_sched.npwait, 1);
    atomic_fetch_add(&tzr_sched.npwait_urgent, 1);
}

static tzr_m *tzr_pwait_pop(void) {
    tzr_m *m = tzr_sched.pwait;
    if (m != NULL) {
        tzr_sched.pwait = m->link;
        if (tzr_sched.pwait == NULL) tzr_sched.pwait_tail = NULL;
        atomic_fetch_sub(&tzr_sched.npwait, 1);
        if (m->pwait_urgent) {
            m->pwait_urgent = 0;
            atomic_fetch_sub(&tzr_sched.npwait_urgent, 1);
        }
    }
    return m;
}

/* tzr_sched.lock held (or the scheduler not started). An M that is back from a blocking call and
 * waits for a P takes it first. */
static void tzr_pidleput(tzr_p *p) {
    atomic_store_explicit(&p->status, TZR_P_IDLE, memory_order_relaxed);
    tzr_m *waiter = tzr_pwait_pop();
    if (waiter) {
        waiter->nextp = p;
        tzr_note_wake(&waiter->park);
        return;
    }
    p->link = tzr_sched.pidle;
    tzr_sched.pidle = p;
    atomic_fetch_add(&tzr_sched.npidle, 1);
}

/* The M runs Gs on p from now on. It starts in the scheduler: no G runs on p yet (TZ10). */
static void tzr_wirep(tzr_m *m, tzr_p *p) {
    m->p = p;
    atomic_store_explicit(&p->runm, NULL, memory_order_relaxed);
    atomic_store_explicit(&p->run_lo, 0, memory_order_relaxed);
    atomic_store_explicit(&p->run_hi, 0, memory_order_relaxed);
    atomic_store_explicit(&p->status, TZR_P_RUNNING, memory_order_relaxed);
}

static void *tzr_mstart(void *arg);

/* Starts an M with a P (an idle one when p is NULL). tzr_sched.lock not held. */
static void tzr_startm(tzr_p *p, int spinning) {
    tzr_mutex_lock(&tzr_sched.lock);
    if (p == NULL) {
        p = tzr_pidleget();
        if (p == NULL) {
            if (spinning) atomic_fetch_sub(&tzr_sched.nmspinning, 1); /* before another P can be seen idle */
            tzr_mutex_unlock(&tzr_sched.lock);
            return;
        }
    }
    tzr_m *m = tzr_sched.midle;
    if (m) {
        tzr_sched.midle = m->link;
        tzr_sched.nmidle--;
        m->nextp = p;
        m->spinning = spinning;
        tzr_mutex_unlock(&tzr_sched.lock);
        tzr_note_wake(&m->park);
        return;
    }
    m = calloc(1, sizeof *m);
    if (m == NULL) tzr_fatal("out of memory starting a scheduler thread");
    tzr_note_init(&m->park);
    m->nextp = p;
    m->spinning = spinning;
    m->rand = 0x9E3779B97F4A7C15ULL ^ (uint64_t)(uintptr_t)m;
    tzr_sched.mcount++;
#if defined(TZR_TEST_INTROSPECTION) && !defined(TZR_ASYNC)
    atomic_store_explicit(&m->all_next, atomic_load_explicit(&tzr_sched.allm, memory_order_relaxed), memory_order_relaxed);
    atomic_store_explicit(&tzr_sched.allm, m, memory_order_release); /* tzr_sched.lock is held */
#endif
    tzr_mutex_unlock(&tzr_sched.lock);
    tzr_thread_start(tzr_mstart, m, TZR_G0_STACK, "cannot start a scheduler thread");
}

static void tzr_wakep(void) {
    if (atomic_load(&tzr_sched.npidle) == 0) return;
    int expected = 0;
    if (atomic_load(&tzr_sched.nmspinning) != 0 || !atomic_compare_exchange_strong(&tzr_sched.nmspinning, &expected, 1)) return;
    tzr_startm(NULL, 1);
}

static void tzr_checkdead(void);

/* Parks the M until tzr_startm gives it a P. tzr_sched.lock held on entry, not on return. */
static void tzr_stopm(tzr_m *m) {
    m->link = tzr_sched.midle;
    tzr_sched.midle = m;
    tzr_sched.nmidle++;
    tzr_checkdead();
    tzr_mutex_unlock(&tzr_sched.lock);
    tzr_note_sleep(&m->park);
    tzr_wirep(m, m->nextp);
    m->nextp = NULL;
}

/* ---------------------------------------------------------------- deadlock */

static tzr_g *tzr_pseudo_list; /* every pseudo-G, linked through `link` (tzr_sched.lock) */

/* Hooks set only by features that let a thread outside the runtime wake a wait (GB37): shared
 * anchors (when the anchor table is first allocated) and MainThread on Apple (weak variable,
 * because a library unit compiles tzroutine.c and mainthread-darwin.c as one translation unit).
 * Both run with tzr_sched.lock held and call `again` once the pending work is gone. */
static int (*_Atomic tsuzuri_tz_anchor_waits_hook)(void (*again)(void));
#if defined(__APPLE__)
extern int pthread_main_np(void);
__attribute__((weak, visibility("hidden"))) int (*tsuzuri_mainthread_waits_hook)(void (*again)(void));
#endif

static void tzr_report_deadlock(void) {
    /* tzr_sched.lock held */
    int64_t waiting = 0;
    char reasons[512] = "";
    tzr_lock_acquire(&tzr_sched.allgs_lock);
    for (tzr_g *g = tzr_sched.allgs; g; g = g->all_next) {
        if (atomic_load(&g->status) != TZR_G_WAITING) continue;
        waiting++;
        if (strlen(reasons) < 400 && g->wait_reason && !strstr(reasons, g->wait_reason)) {
            if (reasons[0]) strcat(reasons, ", ");
            strcat(reasons, g->wait_reason);
        }
    }
    tzr_lock_release(&tzr_sched.allgs_lock);
    for (tzr_g *g = tzr_pseudo_list; g; g = g->link) {
        if (atomic_load(&g->status) != TZR_G_WAITING) continue;
        if (strlen(reasons) < 400 && g->wait_reason && !strstr(reasons, g->wait_reason)) {
            if (reasons[0]) strcat(reasons, ", ");
            strcat(reasons, g->wait_reason);
        }
    }
    char buffer[640];
    int length = snprintf(
        buffer,
        sizeof buffer,
        "Tsuzuri runtime: all tzroutines are asleep - deadlock! (%lld waiting%s%s)\n",
        (long long)(waiting + tzr_sched.npseudo_parked),
        reasons[0] ? ": " : "",
        reasons
    );
    if (length > 0) {
        size_t count = (size_t)length < sizeof buffer ? (size_t)length : sizeof buffer - 1;
        tzr_report(buffer, count);
    }
}

static void tzr_look_again(void);

#if defined(__APPLE__)
static int tzr_main_parked(void) {
    /* tzr_sched.lock held */
    for (tzr_g *g = tzr_pseudo_list; g; g = g->link) {
        if (g->on_main && atomic_load(&g->status) == TZR_G_WAITING) return 1;
    }
    return 0;
}
#endif

static int tzr_outside_may_wake(void) {
    int (*anchor_hook)(void (*again)(void)) = atomic_load_explicit(&tsuzuri_tz_anchor_waits_hook, memory_order_acquire);
    if (anchor_hook != NULL && anchor_hook(tzr_look_again)) return 1;
#if defined(__APPLE__)
    if (tsuzuri_mainthread_waits_hook != NULL && !tzr_main_parked() &&
        tsuzuri_mainthread_waits_hook(tzr_look_again)) {
        return 1;
    }
#endif
    return 0;
}

/* Called with tzr_sched.lock held whenever an M goes idle or a pseudo-G parks. */
static TZR_NOINLINE void tzr_checkdead(void) {
    if (tzr_sched.deadlocked) return;
    /* An M in a blocking call (TZ08) counts as running: its call may return and wake a G. One that
     * sleeps while its locked G waits does not. */
    int running = tzr_sched.mcount - tzr_sched.nmidle - tzr_sched.nmlocked + tzr_sched.npseudo_running;
    if (running > 0) return;
    if (atomic_load(&tzr_sched.runq_size) > 0) return;
    if (atomic_load(&tzr_sched.ntimers) > 0) return;
    if (atomic_load(&tzr_sched.nnetwait) > 0) return; /* the network may wake a G */
    if (atomic_load(&tzr_sched.ngoroutines) == 0 && tzr_sched.npseudo_parked == 0) return;
    for (int i = 0; i < tzr_sched.nprocs; i++)
        if (!tzr_runq_empty(tzr_sched.allp[i])) return;
    if (tzr_outside_may_wake()) return;
    tzr_sched.deadlocked = 1;
    tzr_report_deadlock();
    /* Wake every parked pseudo-G with doomed = 1: its operation returns the deadlock status and the
     * generated code traps at that call site. With no pseudo-G parked, trap here. */
    int woke = 0;
    for (tzr_g *g = tzr_pseudo_list; g; g = g->link) {
        if (atomic_load(&g->status) == TZR_G_WAITING) {
            g->doomed = 1;
            atomic_store(&g->status, TZR_G_RUNNING);
            tzr_sched.npseudo_parked--;
            tzr_sched.npseudo_running++;
            tzr_note_wake(&g->note);
            woke++;
        }
    }
    if (!woke) TZR_TRAP();
    /* The woken pseudo-Gs run now; a host that handles the status may wait again, and a later
     * deadlock must be found again. */
    tzr_sched.deadlocked = 0;
}

/* Re-runs deadlock detection after an external wake source (last timer, shared anchor, MainThread)
 * drains (R3 allows the lock order). */
static void tzr_look_again(void) {
    tzr_mutex_lock(&tzr_sched.lock);
    tzr_checkdead();
    tzr_mutex_unlock(&tzr_sched.lock);
}

/* ---------------------------------------------------------------- preemption requests (TZ10) */

/* How many Ps sysmon has asked to give up their G, of those that have not answered (TZ10). The
 * generated code of a program that spawns reads it at function entries and at the back edges of
 * loops that call (load atomic monotonic), and calls tsuzuri_tz_preempt_check when it is not 0. */
TZR_API _Atomic int32_t tsuzuri_tz_preempt_pending;

/* Takes back sysmon's request to p, if there is one: its G answered, or another G runs there. */
static void tzr_preempt_clear(tzr_p *p) {
    if (atomic_load_explicit(&p->preempt, memory_order_relaxed)
        && atomic_exchange_explicit(&p->preempt, 0, memory_order_acquire))
        atomic_fetch_sub_explicit(&tsuzuri_tz_preempt_pending, 1, memory_order_relaxed);
}

/* Sysmon asks the G on p to yield; 0 when p was asked already. The count goes up before the request
 * is published (release), so whoever takes the request (acquire) subtracts one that is counted: the
 * count is never below the requests that wait, and a check that finds it above them takes nothing. */
static int tzr_preempt_ask(tzr_p *p) {
    atomic_fetch_add_explicit(&tsuzuri_tz_preempt_pending, 1, memory_order_relaxed);
    int expected = 0;
    if (atomic_compare_exchange_strong_explicit(&p->preempt, &expected, 1, memory_order_release,
                                                memory_order_relaxed))
        return 1;
    atomic_fetch_sub_explicit(&tsuzuri_tz_preempt_pending, 1, memory_order_relaxed);
    return 0;
}

/* What runs on p now: G g on M m, or nothing. Sysmon reads the M (to signal it) and the handler of
 * the signal reads the stack (TZ10 Phase 2); both are published before the G runs. A pseudo-G and a
 * fiber (Windows) have no stack of the runtime's. */
static void tzr_p_running(tzr_p *p, tzr_m *m, tzr_g *g) {
    uintptr_t lo = g && g->stack ? (uintptr_t)g->stack + g->guard_size : 0;
    atomic_store_explicit(&p->async_armed, 0, memory_order_relaxed);
    atomic_store_explicit(&p->run_lo, lo, memory_order_relaxed);
    atomic_store_explicit(&p->run_hi, lo ? lo + g->stack_size : 0, memory_order_relaxed);
    atomic_store_explicit(&p->runm, m, memory_order_release);
}

/* ---------------------------------------------------------------- scheduling */

#if defined(TZR_OBJC_POOLS)
static void tzr_after_yield(tzr_m *m, tzr_g *g);
static void tzr_after_exit(tzr_m *m, tzr_g *g);
#endif

static void tzr_execute(tzr_m *m, tzr_g *g) {
    tzr_p *p = m->p;
#if defined(TZR_OBJC_POOLS)
    /* M10: on g0, on this M's thread, where the G runs until it comes back here. A G that is locked
     * to its M waits and yields on its own stack (tzr_park_locked, tzr_yield_locked), so a pool that
     * it pushed itself (ObjC.pool) is above this one for as long as it lasts. */
    void *pool = objc_autoreleasePoolPush();
#endif
    m->curg = g;
    atomic_store_explicit(&p->schedtick, atomic_load_explicit(&p->schedtick, memory_order_relaxed) + 1,
                          memory_order_relaxed);
    tzr_preempt_clear(p); /* asked of the G before: this is a new one */
    tzr_p_running(p, m, g);
    atomic_store(&g->status, TZR_G_RUNNING);
#if defined(TZR_TSAN)
    TZR_TSAN_SWITCH(g->tsan_fiber);
#endif
#if defined(TZR_ASAN)
    void *fake = NULL;
    TZR_ASAN_START(&fake, g->stack + g->guard_size, g->stack_size);
#endif
    TZR_TO_G(m, g);
#if defined(TZR_ASAN)
    TZR_ASAN_FINISH(fake, NULL, NULL);
#endif
    /* back on g0: the G parked, yielded or exited (on this M, which may hold another P by now) */
    if (m->p) tzr_p_running(m->p, NULL, NULL);
    tzr_g *prev = m->curg;
    m->curg = NULL;
    void (*after)(tzr_m *, tzr_g *) = m->after;
    m->after = NULL;
#if defined(TZR_OBJC_POOLS)
    /* The pop frees only what the G does not own: the generated code retains a +0 result before
     * the G can give its thread back (inside the blocking call of the extern function or the
     * message). The M has no current G here, so code that a `dealloc` calls runs as on a thread of
     * the host. A G that yielded or ended cannot run again before `after`, so its objects are gone
     * when it goes on, and when the boundary that waits for it is told that it ended. A G that
     * waits holds the locks of its wait until `after` (R1), and no `dealloc` may run under a lock of
     * the runtime: its pop is after them, and whoever wakes the G at once may run it before the
     * pop is over. */
    int early = after == tzr_after_yield || after == tzr_after_exit;
    if (early) objc_autoreleasePoolPop(pool);
#endif
    if (after) after(m, prev);
#if defined(TZR_OBJC_POOLS)
    if (!early) objc_autoreleasePoolPop(pool);
#endif
}

#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
typedef struct {
    tzr_g *head;
    tzr_g *tail;
    int64_t count;
} tzr_g_list;

static inline tzr_g *tzr_glist_pop_runnable(tzr_g_list *list);
static void tzr_injectglist(tzr_g_list *list);
static int tzr_netpoll_should_poll(void);
static void tzr_netpoll(int64_t delay_ns, tzr_g_list *list);
#endif

#if defined(TZR_TSAN)
#define TZR_PARK_SPIN_ITERS 16
#elif defined(__aarch64__) || defined(_M_ARM64)
#define TZR_PARK_SPIN_ITERS 512
#else
#define TZR_PARK_SPIN_ITERS 128
#endif

static inline void tzr_cpu_pause(void) {
#if defined(__x86_64__) || defined(_M_X64)
    __builtin_ia32_pause();
#elif defined(__aarch64__) || defined(_M_ARM64)
    __asm__ volatile("yield" ::: "memory");
#endif
}

/* PR46: bounded, throttled user-space pause-spin before releasing `m->p` and entering an OS
 * kernel wait (`ulock` / `futex` / `SleepConditionVariableSRW`). Active only when `nprocs > 1`
 * and throttled so `spinning * 2 < nprocs` (at least 1 when `nprocs == 2`). Clearing `m->spinning`
 * before polling lets `tzr_wakep` signal any already-idle peers in parallel when a multi-task
 * burst arrives, while `iter == 0` rechecks all queues after `nmspinning` drops and the unchanged
 * post-`tzr_pidleput` barrier still guards final parking. */
static int tzr_park_spin(tzr_m *m) {
    int nprocs = tzr_sched.nprocs;
    if (nprocs <= 1) return 0;
    if (atomic_load_explicit(&tzr_sched.npwait, memory_order_acquire) != 0) return 0;
    int cur = atomic_load_explicit(&tzr_sched.nparkspin, memory_order_relaxed);
    for (;;) {
        if ((cur + 1) * 2 >= nprocs && !(nprocs == 2 && cur == 0)) return 0;
        if (atomic_compare_exchange_weak_explicit(
                &tzr_sched.nparkspin, &cur, cur + 1, memory_order_acquire, memory_order_relaxed))
            break;
    }
    int last_spinner = 0;
    if (m->spinning) {
        m->spinning = 0;
        last_spinner = atomic_fetch_sub_explicit(&tzr_sched.nmspinning, 1, memory_order_acq_rel) == 1;
    }
    tzr_p *p = m->p;
    int found = 0;
    int aborted_for_pwait = 0;
    for (int iter = 0; iter < TZR_PARK_SPIN_ITERS; iter++) {
        if (atomic_load_explicit(&tzr_sched.npwait, memory_order_acquire) != 0) {
            aborted_for_pwait = 1;
            break;
        }
        if (atomic_load_explicit(&tzr_sched.runq_size, memory_order_acquire) > 0
            || !tzr_runq_empty(p)) {
            found = 1;
            break;
        }
        if ((iter & 15) == 0) {
            for (int i = 0; i < nprocs; i++) {
                tzr_p *peer = tzr_sched.allp[i];
                if (peer != p && !tzr_runq_empty(peer)) {
                    found = 1;
                    break;
                }
            }
            if (found) break;
        }
        tzr_cpu_pause();
        tzr_cpu_pause();
        tzr_cpu_pause();
        tzr_cpu_pause();
    }
    atomic_fetch_sub_explicit(&tzr_sched.nparkspin, 1, memory_order_release);
    if (aborted_for_pwait && last_spinner) tzr_wakep();
    return found;
}

static tzr_g *tzr_findrunnable(tzr_m *m) {
    int spun = 0;
    for (;;) {
        tzr_p *p = m->p;
        tzr_g *g;
        if (atomic_load_explicit(&p->schedtick, memory_order_relaxed) % 61 == 0 && atomic_load(&tzr_sched.runq_size) > 0) {
            tzr_mutex_lock(&tzr_sched.lock);
            g = tzr_globrunqget(p, 1);
            tzr_mutex_unlock(&tzr_sched.lock);
            if (g) return g;
        }
        if ((g = tzr_runqget(p))) return g;
        if (atomic_load(&tzr_sched.runq_size) > 0) {
            tzr_mutex_lock(&tzr_sched.lock);
            g = tzr_globrunqget(p, 0);
            tzr_mutex_unlock(&tzr_sched.lock);
            if (g) return g;
        }
        /* steal, unless enough Ms are already spinning */
        int busy = tzr_sched.nprocs - atomic_load(&tzr_sched.npidle);
        if (m->spinning || 2 * atomic_load(&tzr_sched.nmspinning) < busy) {
            if (!m->spinning) {
                m->spinning = 1;
                atomic_fetch_add(&tzr_sched.nmspinning, 1);
            }
            for (int round = 0; round < 4; round++) {
                int start = (int)(tzr_rand(&m->rand) % (uint64_t)tzr_sched.nprocs);
                for (int i = 0; i < tzr_sched.nprocs; i++) {
                    tzr_p *victim = tzr_sched.allp[(start + i) % tzr_sched.nprocs];
                    if (victim == p) continue;
                    if ((g = tzr_runqsteal(p, victim, round == 3))) return g;
                }
            }
        }
#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
        /* PR26/PR21: poll ready sockets without blocking before releasing P and parking, so a worker
         * M can execute the next ready request on its own core without a cross-thread wakeup hop. */
        if (tzr_netpoll_should_poll()) {
            tzr_g_list polled = {0};
            tzr_netpoll(0, &polled);
            if (polled.head != NULL) {
                tzr_g *first = tzr_glist_pop_runnable(&polled);
                if (polled.head != NULL) tzr_injectglist(&polled);
                if (first != NULL) return first;
            }
        }
#endif
        /* nothing: briefly pause-spin in user space for burst arrivals (PR46), then give P back */
        if (!spun) {
            spun = 1;
            if (tzr_park_spin(m)) {
                if (!m->spinning) tzr_wakep();
                continue;
            }
        }
        tzr_mutex_lock(&tzr_sched.lock);
        if (atomic_load(&tzr_sched.runq_size) > 0) {
            g = tzr_globrunqget(p, 0);
            tzr_mutex_unlock(&tzr_sched.lock);
            if (g) return g;
            continue;
        }
        tzr_pidleput(p);
        m->p = NULL;
        if (m->spinning) { /* before the P can be seen idle */
            m->spinning = 0;
            atomic_fetch_sub(&tzr_sched.nmspinning, 1);
        }
        tzr_mutex_unlock(&tzr_sched.lock);
        /* A G may have been queued after our last look: before nmspinning dropped, or by the last
         * spinner, which looked for an idle P before this one was published. Look again, spinning
         * or not, or nobody would wake for it. */
        for (int i = 0; i < tzr_sched.nprocs; i++) {
            if (!tzr_runq_empty(tzr_sched.allp[i]) || atomic_load(&tzr_sched.runq_size) > 0) {
                tzr_mutex_lock(&tzr_sched.lock);
                tzr_p *again = tzr_pidleget();
                tzr_mutex_unlock(&tzr_sched.lock);
                if (again) {
                    tzr_wirep(m, again);
                    m->spinning = 1;
                    atomic_fetch_add(&tzr_sched.nmspinning, 1);
                }
                break;
            }
        }
        if (m->p) continue;
        tzr_mutex_lock(&tzr_sched.lock);
        tzr_stopm(m); /* returns with m->p set */
    }
}

/* An M back from a blocking call waits for a P, which only an M that runs out of work gives back:
 * one that keeps finding work, say a tzroutine that yields until the waiting one sets a flag, would
 * keep its P for ever. So between two Gs an M hands its P (with its queue) to a waiting M and
 * stops; the G it ran last is in a queue already. An M that tzr_wakep started is still spinning
 * here: it stops spinning before it parks, or tzr_wakep would never start an M again, and as the
 * last spinner it wakes another for the work that it was started for, as tzr_schedule does. With
 * tzr_sched.lock not held. */
static void tzr_serve_pwait(tzr_m *m) {
    if (atomic_load(&tzr_sched.npwait) == 0) return;
    tzr_mutex_lock(&tzr_sched.lock);
    tzr_m *waiter = tzr_pwait_pop();
    if (waiter == NULL) {
        tzr_mutex_unlock(&tzr_sched.lock);
        return;
    }
    waiter->nextp = m->p;
    m->p = NULL;
    tzr_note_wake(&waiter->park);
    if (m->spinning) {
        m->spinning = 0;
        if (atomic_fetch_sub(&tzr_sched.nmspinning, 1) == 1) {
            /* tzr_startm takes the lock; meanwhile this M, not idle, counts as running for
             * tzr_checkdead */
            tzr_mutex_unlock(&tzr_sched.lock);
            tzr_wakep();
            tzr_mutex_lock(&tzr_sched.lock);
        }
    }
    tzr_stopm(m); /* returns with a P */
}

static void tzr_schedule(tzr_m *m) {
    for (;;) {
        tzr_serve_pwait(m);
        tzr_g *g = tzr_findrunnable(m);
        if (m->spinning) {
            m->spinning = 0;
            if (atomic_fetch_sub(&tzr_sched.nmspinning, 1) == 1) tzr_wakep();
        }
        tzr_execute(m, g);
    }
}

#if defined(TZR_ASYNC)
static void tzr_async_thread(tzr_m *m);
#endif

static void *tzr_mstart(void *arg) {
    tzr_m *m = arg;
    tzr_tls_m = m;
#if defined(TZR_TSAN)
    m->tsan_g0 = __tsan_get_current_fiber();
#endif
#if defined(_WIN32)
    m->g0_fiber = ConvertThreadToFiberEx(NULL, FIBER_FLAG_FLOAT_SWITCH);
    if (m->g0_fiber == NULL) tzr_fatal("cannot make a scheduler thread a fiber");
#endif
#if defined(TZ_STACK_GUARD)
    tsuzuri_stack_scheduler_thread(); /* the alternate stack on which stack.c reports an overflow */
#endif
#if defined(TZR_ASYNC)
    tzr_async_thread(m);
#endif
    tzr_wirep(m, m->nextp);
    m->nextp = NULL;
    tzr_schedule(m);
    return NULL;
}

/* A whole decimal number in [low, high] from the environment, or `fallback` for anything else. */
static long tzr_env(const char *name, long low, long high, long fallback) {
    const char *text = getenv(name);
    if (text == NULL || *text == '\0') return fallback;
    char *end = NULL;
    errno = 0;
    long n = strtol(text, &end, 10);
    if (errno != 0 || end == text || *end != '\0' || n < low || n > high) return fallback;
    return n;
}

/* Time.msleep (src/runtime/os.c) on a tzroutine waits like Time.sleep instead of stopping the M's
 * thread (TZ05). os.c and this file are in one translation unit when both are used, so the hook has
 * one definition; a program without tzroutines leaves it null. */
#ifndef TSUZURI_OS_SLEEP_HOOK_DEFINED
#define TSUZURI_OS_SLEEP_HOOK_DEFINED
#if defined(_WIN32)
__attribute__((selectany)) int32_t (*_Atomic tsuzuri_os_sleep_hook)(int64_t) = 0;
#else
__attribute__((weak, visibility("hidden"))) int32_t (*_Atomic tsuzuri_os_sleep_hook)(int64_t);
#endif
#endif
static int32_t tzr_sleep_if_routine(int64_t ns);
TZR_API void tsuzuri_tz_blocking_enter(void);
TZR_API void tsuzuri_tz_blocking_exit(void);
static void tzr_boundary_enter(tsuzuri_boundary_state *state);
static void tzr_abandon(const tsuzuri_boundary_state *state);
static int32_t tzr_net_ctx_status(void *opaque);
#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
static int32_t tzr_netpoll_wait(intptr_t fd, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t),
                                int64_t handle);
static int32_t tzr_netpoll_wait_ctx(intptr_t fd, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t),
                                    int64_t handle, void *ctx);
static void tzr_netpoll_close(intptr_t fd);
#if defined(__linux__)
static void tzr_netpoll_dgram_read(intptr_t fd);
#endif
#endif

static void tzr_init(void) {
    long cpus = tzr_online_cpus();
    int nprocs = cpus < 1 ? 1 : (cpus > TZR_MAXPROCS ? TZR_MAXPROCS : (int)cpus);
    nprocs = (int)tzr_env("TSUZURI_MAXPROCS", 1, TZR_MAXPROCS, nprocs);
    size_t page = tzr_page_size();
    long stack_kib = tzr_env("TSUZURI_TZROUTINE_STACK_KIB", 64, 1048576, -1);
    tzr_sched.stack_overridden = stack_kib > 0;
    size_t stack = (stack_kib > 0 ? (size_t)stack_kib : (size_t)(TZR_DEFAULT_STACK / 1024)) * 1024;
    tzr_sched.page_size = page;
    tzr_sched.stack_size = (stack + page - 1) / page * page;
    tzr_sched.class_usable[TZR_CLASS_SMALL] = ((size_t)TZR_CLASS0_USABLE + page - 1) / page * page;
    tzr_sched.class_usable[TZR_CLASS_MEDIUM] = ((size_t)TZR_CLASS1_USABLE + page - 1) / page * page;
    tzr_sched.class_usable[TZR_CLASS_DEFAULT] = tzr_sched.stack_size;
    size_t small_guard = ((size_t)TZR_SMALL_GUARD + page - 1) / page * page;
    size_t default_guard = ((size_t)TZR_GUARD + page - 1) / page * page;
    /* GB08: C runtime code is not stack-probed, so each class guard must exceed the largest C
     * frame callable on it (< 16 KiB on Class 0; up to 70 KiB such as Net.read on Class 1). */
    tzr_sched.class_guard[TZR_CLASS_SMALL] = small_guard;
    tzr_sched.class_guard[TZR_CLASS_MEDIUM] = default_guard;
    tzr_sched.class_guard[TZR_CLASS_DEFAULT] = default_guard;
    tzr_sched.nprocs = nprocs;
#if defined(_WIN32)
    tzr_fiber_guarantee_init();
#endif
#if defined(TZ_STACK_GUARD)
    atomic_store_explicit(&tsuzuri_stack_guard_hook, tsuzuri_tz_stack_guard_hit, memory_order_release);
#endif
    atomic_store_explicit(&tsuzuri_os_sleep_hook, tzr_sleep_if_routine, memory_order_release);
    atomic_store_explicit(&tsuzuri_blocking_enter_hook, tsuzuri_tz_blocking_enter, memory_order_release);
    atomic_store_explicit(&tsuzuri_blocking_exit_hook, tsuzuri_tz_blocking_exit, memory_order_release);
#if defined(_WIN32)
    if (TZ_BOUNDARY_HOOKS_PRESENT) {
        atomic_store_explicit(&tsuzuri_boundary_hooks.enter, tzr_boundary_enter, memory_order_release);
        atomic_store_explicit(&tsuzuri_boundary_hooks.abandon, tzr_abandon, memory_order_release);
    }
#else
    atomic_store_explicit(&tsuzuri_boundary_hooks.enter, tzr_boundary_enter, memory_order_release);
    atomic_store_explicit(&tsuzuri_boundary_hooks.abandon, tzr_abandon, memory_order_release); /* trap.c, after a trap that a boundary caught */
#endif
    atomic_store_explicit(&tsuzuri_net_ctx_status_hook, tzr_net_ctx_status, memory_order_release);
#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
    atomic_store_explicit(&tsuzuri_net_wait_hook, tzr_netpoll_wait, memory_order_release);
    atomic_store_explicit(&tsuzuri_net_wait_ctx_hook, tzr_netpoll_wait_ctx, memory_order_release);
    atomic_store_explicit(&tsuzuri_net_close_hook, tzr_netpoll_close, memory_order_release);
#if defined(__linux__)
    atomic_store_explicit(&tsuzuri_net_dgram_read_hook, tzr_netpoll_dgram_read, memory_order_release);
#endif
#endif
    for (int i = nprocs - 1; i >= 0; i--) {
        tzr_p *p = calloc(1, sizeof *p);
        if (p == NULL) tzr_fatal("out of memory starting the scheduler");
        p->id = i;
        atomic_store_explicit(&p->net_timer0_when, -1, memory_order_relaxed);
        tzr_sched.allp[i] = p;
        tzr_pidleput(p);
    }
}

static void tzr_start(void) { tzr_run_once(&tzr_sched.once, tzr_init); }

/* ---------------------------------------------------------------- pseudo-G */

static tzr_once tzr_pseudo_key_once = TZR_ONCE_INIT;

/* A thread that ends takes its pseudo-G with it. It cannot be parked or inside a scope then: a
 * host thread returns from the export only after tsuzuri_tz_scope_leave. */
static void tzr_pseudo_destroy(void *arg) {
    tzr_g *g = arg;
    tzr_tls_pseudo = NULL; /* a later destructor of this thread that calls in gets a fresh pseudo-G */
    tzr_mutex_lock(&tzr_sched.lock);
    for (tzr_g **link = &tzr_pseudo_list; *link; link = &(*link)->link) {
        if (*link == g) {
            *link = g->link;
            break;
        }
    }
    if (!g->outside) {
        tzr_sched.npseudo_running--;
        tzr_checkdead(); /* the last running thread may leave only parked participants */
    }
    tzr_mutex_unlock(&tzr_sched.lock);
    tzr_note_destroy(&g->note);
    free(g->held);
    free(g);
}

#if defined(_WIN32)
/* The pseudo-G of a thread goes when the thread ends: the loader calls the TLS callbacks of the
 * module with DLL_THREAD_DETACH on the ending thread, whatever fibers the thread ran (a pseudo-G is
 * the thread's). It does not call them when the process exits (that is DLL_PROCESS_DETACH, after
 * ExitProcess has stopped the other threads, one of which may hold a lock), so nothing is freed
 * then. The section is in the TLS directory of the CRT, which _Thread_local links in. */
static void NTAPI tzr_tls_callback(PVOID module, DWORD reason, PVOID reserved) {
    (void)module;
    (void)reserved;
    if (reason == DLL_THREAD_DETACH && tzr_tls_pseudo != NULL) tzr_pseudo_destroy(tzr_tls_pseudo);
}
__attribute__((section(".CRT$XLB"), used)) static const PIMAGE_TLS_CALLBACK tzr_tls_callback_entry = tzr_tls_callback;
static void tzr_pseudo_key_init(void) {}
static void tzr_pseudo_key_set(tzr_g *g) { (void)g; }
#else
static pthread_key_t tzr_pseudo_key;
static void tzr_pseudo_key_init(void) {
    if (pthread_key_create(&tzr_pseudo_key, tzr_pseudo_destroy) != 0) tzr_fatal("cannot create a thread key");
}
static void tzr_pseudo_key_set(tzr_g *g) { pthread_setspecific(tzr_pseudo_key, g); }
#endif

static tzr_g *tzr_pseudo(void) {
    tzr_g *g = tzr_tls_pseudo;
    if (g) {
        if (g->outside) {
            tzr_mutex_lock(&tzr_sched.lock);
            g->outside = 0;
            tzr_sched.npseudo_running++;
            tzr_mutex_unlock(&tzr_sched.lock);
        }
        return g;
    }
    tzr_start();
    tzr_run_once(&tzr_pseudo_key_once, tzr_pseudo_key_init);
    g = calloc(1, sizeof *g);
    if (g == NULL) tzr_fatal("out of memory");
    g->kind = TZR_KIND_THREAD;
#if defined(__APPLE__)
    g->on_main = (uint8_t)(pthread_main_np() != 0);
#endif
    atomic_store(&g->status, TZR_G_RUNNING);
    g->rand = 0x2545F4914F6CDD1DULL ^ (uint64_t)(uintptr_t)g;
    g->id = atomic_fetch_add(&tzr_sched.next_id, 1) + 1;
    tzr_note_init(&g->note);
    tzr_mutex_lock(&tzr_sched.lock);
    g->link = tzr_pseudo_list;
    tzr_pseudo_list = g;
    tzr_sched.npseudo_running++;
    tzr_mutex_unlock(&tzr_sched.lock);
    tzr_tls_pseudo = g;
    tzr_pseudo_key_set(g);
    return g;
}

/* ---------------------------------------------------------------- park and ready */

static void tzr_after_park(tzr_m *m, tzr_g *g) {
    (void)g;
    void (*unlock)(void *) = m->after_unlock;
    void *arg = m->after_arg;
    m->after_unlock = NULL;
    if (unlock) unlock(arg);
}

/* G -> g0 for a G that will be resumed (park, yield). Under ASan the context that resumes takes its
 * fake stack back and learns the stack of the g0 that resumed it, which may be another M's (R2). */
static void tzr_switch_out(tzr_m *m, tzr_g *g) {
#if defined(TZR_ASAN)
    void *fake = NULL;
    TZR_ASAN_START(&fake, m->g0_bottom, m->g0_size);
#endif
    TZR_TO_G0(m, g);
#if defined(TZR_ASAN)
    m = tzr_this_m();
    TZR_ASAN_FINISH(fake, &m->g0_bottom, &m->g0_size);
#endif
}

static void tzr_handoffp(tzr_p *p);
static void tzr_acquirep(tzr_m *m);

/* A G locked to its M (TZ08: in a callback of a blocking call, or Routine.with_locked_thread) waits
 * on its thread, as a pseudo-G does, so that it goes on there: the M gives its P to whoever runs
 * what is queued (as sysmon does for a blocking call) and takes a P again when the G is woken.
 * While it sleeps, the M does not count as running for the deadlock detector. */
static int tzr_park_locked(tzr_m *m, tzr_g *g, void (*unlock)(void *), void *arg) {
    tzr_p *p = m->p;
    m->p = NULL;
    tzr_mutex_lock(&tzr_sched.lock);
    atomic_store(&g->status, TZR_G_WAITING);
    tzr_sched.nmlocked++;
    tzr_mutex_unlock(&tzr_sched.lock);
    if (unlock) unlock(arg);
    tzr_handoffp(p);
    tzr_mutex_lock(&tzr_sched.lock);
    tzr_checkdead();
    tzr_mutex_unlock(&tzr_sched.lock);
    tzr_note_sleep(&g->note);
    tzr_acquirep(m);
    return 0;
}

/* Parks the current G until tzr_ready. `unlock(arg)` runs once the G is off its stack (R1).
 * Returns 1 only for a pseudo-G that the deadlock detector woke. */
static int tzr_park(void (*unlock)(void *), void *arg, const char *reason) {
    tzr_g *g = tzr_current();
    g->wait_reason = reason;
    if (g->kind == TZR_KIND_THREAD) {
        tzr_mutex_lock(&tzr_sched.lock);
        atomic_store(&g->status, TZR_G_WAITING);
        tzr_sched.npseudo_running--;
        tzr_sched.npseudo_parked++;
        tzr_mutex_unlock(&tzr_sched.lock);
        if (unlock) unlock(arg);
        tzr_mutex_lock(&tzr_sched.lock);
        tzr_checkdead();
        tzr_mutex_unlock(&tzr_sched.lock);
        tzr_note_sleep(&g->note);
        int doomed = g->doomed;
        g->doomed = 0; /* observed: the next wait starts afresh */
        return doomed;
    }
    tzr_m *m = tzr_this_m();
    if (g->lockedm != NULL) return tzr_park_locked(m, g, unlock, arg);
    atomic_store(&g->status, TZR_G_WAITING);
    m->after = tzr_after_park;
    m->after_unlock = unlock;
    m->after_arg = arg;
#if defined(TZR_TSAN)
    TZR_TSAN_SWITCH(m->tsan_g0);
#endif
    tzr_switch_out(m, g);
    return 0;
}

static void tzr_ready(tzr_g *g) {
    if (g->kind == TZR_KIND_THREAD) {
        tzr_mutex_lock(&tzr_sched.lock);
        if (atomic_load(&g->status) != TZR_G_WAITING) {
            tzr_mutex_unlock(&tzr_sched.lock);
            return; /* doomed already */
        }
        atomic_store(&g->status, TZR_G_RUNNING);
        tzr_sched.npseudo_parked--;
        tzr_sched.npseudo_running++;
        tzr_mutex_unlock(&tzr_sched.lock);
        tzr_note_wake(&g->note);
        return;
    }
    int expected = TZR_G_WAITING;
    if (g->lockedm != NULL) { /* it waits on its own M's thread (tzr_park_locked) */
        tzr_mutex_lock(&tzr_sched.lock);
        if (!atomic_compare_exchange_strong(&g->status, &expected, TZR_G_RUNNING)) tzr_fatal("bad tzroutine status in ready");
        tzr_sched.nmlocked--;
        tzr_mutex_unlock(&tzr_sched.lock);
        tzr_note_wake(&g->note);
        return;
    }
    if (!atomic_compare_exchange_strong(&g->status, &expected, TZR_G_RUNNABLE)) tzr_fatal("bad tzroutine status in ready");
    tzr_m *m = tzr_this_m();
    if (m != NULL && m->p != NULL) {
        tzr_runqput(m->p, g, 1);
    } else {
        tzr_mutex_lock(&tzr_sched.lock);
        tzr_globrunqput(g);
        tzr_mutex_unlock(&tzr_sched.lock);
    }
    tzr_wakep();
}

#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
#if defined(TZR_TEST_INTROSPECTION)
static _Atomic int64_t tzr_netpoll_batch_injects;
static _Atomic int64_t tzr_netpoll_batch_gs;
#endif

static inline void tzr_glist_push(tzr_g_list *list, tzr_g *g) {
    if (g->kind == TZR_KIND_THREAD) {
        tzr_ready(g);
        return;
    }
    g->link = NULL;
    if (list->tail) list->tail->link = g;
    else list->head = g;
    list->tail = g;
    list->count++;
}

/* Removes and readies the first unlocked tzroutine in `list` so the caller can execute it directly. */
static inline tzr_g *tzr_glist_pop_runnable(tzr_g_list *list) {
    tzr_g *prev = NULL;
    for (tzr_g *cur = list->head; cur != NULL; prev = cur, cur = cur->link) {
        if (cur->lockedm != NULL) continue;
        if (prev != NULL) prev->link = cur->link;
        else list->head = cur->link;
        if (list->tail == cur) list->tail = prev;
        list->count--;
        cur->link = NULL;
        int expected = TZR_G_WAITING;
        if (!atomic_compare_exchange_strong(&cur->status, &expected, TZR_G_RUNNABLE))
            tzr_fatal("bad tzroutine status in ready");
        return cur;
    }
    return NULL;
}

#ifndef TZR_INJECT_PAUSE
#define TZR_INJECT_PAUSE() ((void)0)
#endif

/* Injects a batch of woken tzroutines into the scheduler with at most one tzr_sched.lock acquisition
 * per batch, waking up to min(count, npidle) idle Ps outside the lock (PR26). */
static void tzr_injectglist(tzr_g_list *list) {
    if (list->head == NULL) return;
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_netpoll_batch_injects, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&tzr_netpoll_batch_gs, list->count, memory_order_relaxed);
#endif
    tzr_g *batch_head = NULL, *batch_tail = NULL;
    int64_t batch_count = 0;
    tzr_g *locked_head = NULL, *locked_tail = NULL;
    tzr_g *cur = list->head;
    list->head = NULL;
    list->tail = NULL;
    list->count = 0;
    while (cur != NULL) {
        tzr_g *next = cur->link;
        cur->link = NULL;
        if (cur->lockedm != NULL) {
            if (locked_tail) locked_tail->link = cur;
            else locked_head = cur;
            locked_tail = cur;
        } else {
            int expected = TZR_G_WAITING;
            if (!atomic_compare_exchange_strong(&cur->status, &expected, TZR_G_RUNNABLE))
                tzr_fatal("bad tzroutine status in ready");
            if (batch_tail) batch_tail->link = cur;
            else batch_head = cur;
            batch_tail = cur;
            batch_count++;
        }
        cur = next;
    }

    tzr_m *self_m = tzr_this_m();
    if (batch_count > 0 && self_m != NULL && self_m->p != NULL && atomic_load(&tzr_sched.npidle) == 0) {
        tzr_p *p = self_m->p;
        if (batch_count == 1) {
            tzr_runqput(p, batch_head, 1);
            batch_head = batch_tail = NULL;
            batch_count = 0;
        } else {
            uint32_t head = atomic_load_explicit(&p->head, memory_order_acquire);
            uint32_t tail = atomic_load_explicit(&p->tail, memory_order_relaxed);
            uint32_t avail = TZR_RUNQ - (tail - head);
            uint32_t pushed = 0;
            while (batch_head != NULL && pushed < avail) {
                tzr_g *g = batch_head;
                batch_head = g->link;
                g->link = NULL;
                atomic_store_explicit(&p->runq[(tail + pushed) % TZR_RUNQ], g, memory_order_relaxed);
                pushed++;
                batch_count--;
            }
            if (pushed > 0) atomic_store_explicit(&p->tail, tail + pushed, memory_order_release);
            if (batch_head == NULL) batch_tail = NULL;
        }
        TZR_INJECT_PAUSE(); /* tests: another P turns idle after the npidle check above */
        /* Order the ring stores before reading npidle in tzr_wakep, even when locked_head != NULL (GC19). */
        atomic_thread_fence(memory_order_seq_cst);
        tzr_wakep();
        if (batch_count == 0 && locked_head == NULL) return;
    }

    if (batch_count == 0 && locked_head == NULL) return;

    tzr_m *wake_ms[64];
    tzr_m *spawn_ms[64];
    int nwake = 0, nspawn = 0;
    int need_more_wake = 0;

    tzr_mutex_lock(&tzr_sched.lock);
    for (tzr_g *lg = locked_head; lg != NULL; lg = lg->link) {
        int expected = TZR_G_WAITING;
        if (!atomic_compare_exchange_strong(&lg->status, &expected, TZR_G_RUNNING))
            tzr_fatal("bad tzroutine status in ready");
        tzr_sched.nmlocked--;
    }
    if (batch_count > 0) {
        if (tzr_sched.runq_tail) tzr_sched.runq_tail->link = batch_head;
        else tzr_sched.runq_head = batch_head;
        tzr_sched.runq_tail = batch_tail;
        atomic_fetch_add(&tzr_sched.runq_size, batch_count);
        int64_t to_start = batch_count;
        int idle = atomic_load(&tzr_sched.npidle);
        if (to_start > idle) to_start = idle;
        if (to_start > 64) {
            to_start = 64;
            need_more_wake = 1;
        }
        for (int64_t i = 0; i < to_start; i++) {
            tzr_p *p = tzr_pidleget();
            if (p == NULL) break;
            tzr_m *m = tzr_sched.midle;
            if (m != NULL) {
                tzr_sched.midle = m->link;
                tzr_sched.nmidle--;
                m->nextp = p;
                m->spinning = 0;
                wake_ms[nwake++] = m;
            } else {
                m = calloc(1, sizeof *m);
                if (m == NULL) tzr_fatal("out of memory starting a scheduler thread");
                tzr_note_init(&m->park);
                m->nextp = p;
                m->spinning = 0;
                m->rand = 0x9E3779B97F4A7C15ULL ^ (uint64_t)(uintptr_t)m;
                tzr_sched.mcount++;
#if defined(TZR_TEST_INTROSPECTION) && !defined(TZR_ASYNC)
                atomic_store_explicit(&m->all_next, atomic_load_explicit(&tzr_sched.allm, memory_order_relaxed),
                                      memory_order_relaxed);
                atomic_store_explicit(&tzr_sched.allm, m, memory_order_release);
#endif
                spawn_ms[nspawn++] = m;
            }
        }
    }
    tzr_mutex_unlock(&tzr_sched.lock);

    while (locked_head != NULL) {
        tzr_g *lg = locked_head;
        locked_head = lg->link;
        lg->link = NULL;
        tzr_note_wake(&lg->note);
    }
    for (int i = 0; i < nwake; i++) tzr_note_wake(&wake_ms[i]->park);
    for (int i = 0; i < nspawn; i++)
        tzr_thread_start(tzr_mstart, spawn_ms[i], TZR_G0_STACK, "cannot start a scheduler thread");
    if (need_more_wake) tzr_wakep();
}
#endif

/* Wakes g, which a waker took out of a queue that `lock` guards, and releases the lock. A pseudo-G
 * is woken with the lock still held (R3 allows it): one that the deadlock detector woke meanwhile
 * takes the lock to cancel its wait, and so cannot go on before this wake, which is then a no-op. */
static void tzr_ready_unlock(tzr_g *g, tzr_lock *lock) {
    if (g->kind == TZR_KIND_THREAD) {
        tzr_ready(g);
        tzr_lock_release(lock);
    } else {
        tzr_lock_release(lock);
        tzr_ready(g);
    }
}

static void tzr_after_yield(tzr_m *m, tzr_g *g) {
    atomic_store(&g->status, TZR_G_RUNNABLE);
    tzr_mutex_lock(&tzr_sched.lock);
    tzr_globrunqput(g);
    int others = atomic_load(&tzr_sched.runq_size) > 1;
    tzr_mutex_unlock(&tzr_sched.lock);
    if (others || !tzr_runq_empty(m->p)) tzr_wakep();
}

/* A locked G lets what is queued run on its P, or else an M back from a blocking call that waits for
 * a P have it, and takes a P again after them: it stays on its thread. What is queued comes first:
 * the M that runs it serves the waiting Ms between two Gs (tzr_serve_pwait), so two locked Gs that
 * yield in turn hand the P to the queue too, and not only to each other. */
static void tzr_yield_locked(tzr_m *m) {
    tzr_p *p = m->p;
    if (!tzr_runq_empty(p) || atomic_load(&tzr_sched.runq_size) > 0) {
        m->p = NULL;
        tzr_startm(p, 0);
        tzr_acquirep(m); /* behind the Ms that wait already */
        return;
    }
    if (atomic_load(&tzr_sched.npwait) > 0) {
        tzr_mutex_lock(&tzr_sched.lock);
        tzr_m *waiter = tzr_pwait_pop();
        if (waiter != NULL) {
            waiter->nextp = p;
            m->p = NULL;
            tzr_note_wake(&waiter->park);
        }
        tzr_mutex_unlock(&tzr_sched.lock);
        if (m->p == NULL) {
            tzr_acquirep(m); /* behind the M that has the P now */
            return;
        }
    }
    tzr_os_yield();
}

TZR_API void tsuzuri_tz_yield(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) {
        tzr_os_yield();
        return;
    }
    tzr_g *g = m->curg;
    if (g->lockedm != NULL) {
        tzr_yield_locked(m);
        return;
    }
    m->after = tzr_after_yield;
#if defined(TZR_TSAN)
    TZR_TSAN_SWITCH(m->tsan_g0);
#endif
    tzr_switch_out(m, g);
}

/* ---------------------------------------------------------------- spawn and exit */

static void tzr_gdestroy(int cls, tzr_g *g) {
    tzr_lock_acquire(&tzr_sched.allgs_lock);
    if (g->all_prev) g->all_prev->all_next = g->all_next;
    else tzr_sched.allgs = g->all_next;
    if (g->all_next) g->all_next->all_prev = g->all_prev;
    tzr_lock_release(&tzr_sched.allgs_lock);
#if defined(_WIN32)
    DeleteFiber(g->fiber); /* not running: this is g0 */
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_sched.stack_unmaps[cls], 1, memory_order_relaxed);
#else
    (void)cls;
#endif
#else
    if (g->slab != NULL) {
        tzr_slab_free(cls, g->slab, g->slab_slot);
    } else {
        munmap(g->stack, g->guard_size + g->stack_size);
#if defined(TZR_TEST_INTROSPECTION)
        atomic_fetch_add_explicit(&tzr_sched.stack_unmaps[cls], 1, memory_order_relaxed);
#endif
    }
#endif
#if defined(TZR_TSAN)
    __tsan_destroy_fiber(g->tsan_fiber);
#endif
    if (g->note_ready) tzr_note_destroy(&g->note);
    free(g->held);
    free(g);
}

static void tzr_after_exit(tzr_m *m, tzr_g *g) {
    atomic_store(&g->status, TZR_G_DEAD);
    tzr_scope *scope = g->scope;
    g->scope = NULL;
    g->spawn_scope = NULL;
    g->code = NULL;
    g->env = NULL;
    g->locks = 0;
    g->lockedm = NULL;
    /* keep the G and its stack in its size-class pool for the next spawn */
    int cls = (int)g->stack_class;
    tzr_p *p = m->p;
    int local = 0;
    if (p->gfree_count[cls] < TZR_P_GFREE) { /* untrimmed: bounded per class across all Ps */
        local = atomic_fetch_add_explicit(&tzr_sched.local_cached[cls], 1, memory_order_relaxed) < TZR_LOCAL_CACHE;
        if (!local) atomic_fetch_sub_explicit(&tzr_sched.local_cached[cls], 1, memory_order_relaxed);
    }
    if (local) {
        g->link = p->gfree[cls];
        p->gfree[cls] = g;
        p->gfree_count[cls]++;
    } else {
        if (cls != TZR_CLASS_SMALL
            || atomic_load_explicit(&tzr_sched.gfree_count[cls], memory_order_relaxed) >= 1024) {
            tzr_stack_trim(g);
        }
        int limit = tzr_global_cache_limit(cls);
        tzr_lock_acquire(&tzr_sched.gfree_lock[cls]);
        int cur = atomic_load_explicit(&tzr_sched.gfree_count[cls], memory_order_relaxed);
        int keep = cur < limit;
        if (keep) {
            g->link = tzr_sched.gfree[cls];
            tzr_sched.gfree[cls] = g;
            atomic_store_explicit(&tzr_sched.gfree_count[cls], cur + 1, memory_order_relaxed);
        }
        tzr_lock_release(&tzr_sched.gfree_lock[cls]);
        if (!keep) tzr_gdestroy(cls, g);
    }
    tzr_g *waiter = NULL;
    tzr_lock_acquire(&scope->lock);
    /* Before the scope can be seen empty: a join that returns sees the exact count. */
    atomic_fetch_sub(&tzr_sched.ngoroutines, 1);
    if (--scope->live == 0) {
        waiter = scope->waiter;
        scope->waiter = NULL;
    }
    if (waiter) tzr_ready_unlock(waiter, &scope->lock);
    else tzr_lock_release(&scope->lock);
}

#if defined(_WIN32)
/* A G's fiber runs one tzroutine after another: tsuzuri_tz_go reuses a finished G by replacing its
 * code and env, and the next TZR_TO_G returns from the TZR_TO_G0 below into the next iteration. */
static VOID CALLBACK tzr_fiber_start(LPVOID arg) {
    tzr_g *g = arg;
    tzr_fiber_guarantee_set(); /* TZ16: room for the exception of this stack's overflow */
    for (;;) {
        fesetenv(FE_DFL_ENV); /* each routine starts with the default rounding and exception masks */
#if defined(_M_X64) || defined(__x86_64__)
        __asm__ volatile("fnclex"); /* and no x87 exception flag of the routine before */
#endif
        g->code(g->env);
        tzr_m *m = tzr_this_m(); /* R2: the body may have moved this G to another M */
        m->after = tzr_after_exit;
        TZR_TO_G0(m, g);
    }
}
#else
static void tzr_gstart(void) {
    tzr_m *m = tzr_this_m();
#if defined(TZR_ASAN)
    TZR_ASAN_FINISH(NULL, &m->g0_bottom, &m->g0_size); /* first entry: learn the stack of g0 */
#endif
    tzr_g *g = m->curg;
    g->code(g->env);
    m = tzr_this_m(); /* R2: the body may have moved this G to another M */
    m->after = tzr_after_exit;
#if defined(TZR_TSAN)
    TZR_TSAN_SWITCH(m->tsan_g0);
#endif
#if defined(TZR_ASAN)
    TZR_ASAN_START(NULL, m->g0_bottom, m->g0_size); /* this use of the stack ends here */
#endif
    TZR_TO_G0(m, g);
    TZR_TRAP();
}
#endif

static tzr_scope tzr_root_scope = {.boundary = &tzr_root_scope};

static tzr_g *tzr_galloc(int cls) {
    tzr_m *m = tzr_this_m();
    tzr_g *g = NULL;
    if (m && m->p && m->p->gfree[cls]) {
        g = m->p->gfree[cls];
        m->p->gfree[cls] = g->link;
        m->p->gfree_count[cls]--;
        atomic_fetch_sub_explicit(&tzr_sched.local_cached[cls], 1, memory_order_relaxed);
        return g;
    }
    if (atomic_load_explicit(&tzr_sched.gfree_count[cls], memory_order_relaxed) > 0) {
        tzr_lock_acquire(&tzr_sched.gfree_lock[cls]);
        if (tzr_sched.gfree[cls]) {
            g = tzr_sched.gfree[cls];
            tzr_sched.gfree[cls] = g->link;
            int cur = atomic_load_explicit(&tzr_sched.gfree_count[cls], memory_order_relaxed);
            atomic_store_explicit(&tzr_sched.gfree_count[cls], cur - 1, memory_order_relaxed);
        }
        tzr_lock_release(&tzr_sched.gfree_lock[cls]);
        if (g) return g;
    }
    g = calloc(1, sizeof *g);
    if (g == NULL) return NULL;
#if defined(_WIN32)
    size_t reserve = cls == TZR_CLASS_DEFAULT
        ? tzr_sched.stack_size
        : tzr_win_stack_reserve(tzr_sched.class_usable[cls]);
    g->fiber = tzr_fiber_create(reserve, tzr_fiber_start, g);
    if (g->fiber == NULL) {
        free(g);
        return NULL;
    }
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_sched.stack_maps[cls], 1, memory_order_relaxed);
#endif
    g->stack_size = reserve;
    g->guard_size = 0;
#else
    size_t usable = cls == TZR_CLASS_DEFAULT ? tzr_sched.stack_size : tzr_sched.class_usable[cls];
    size_t guard = tzr_sched.class_guard[cls];
    if (tzr_use_slab(cls)) {
        g->stack = tzr_slab_alloc(cls, &g->slab, &g->slab_slot);
    } else {
        g->stack = tzr_stack_map(cls, guard, usable);
    }
    if (g->stack == NULL) {
        free(g);
        return NULL;
    }
    g->stack_size = usable;
    g->guard_size = guard;
#endif
    g->stack_class = (uint8_t)cls;
    g->kind = TZR_KIND_ROUTINE;
#if defined(TZR_TSAN)
    g->tsan_fiber = __tsan_create_fiber(0);
#endif
    g->rand = 0x9E3779B97F4A7C15ULL ^ (uint64_t)(uintptr_t)g;
    tzr_lock_acquire(&tzr_sched.allgs_lock);
    g->all_next = tzr_sched.allgs;
    g->all_prev = NULL;
    if (tzr_sched.allgs) tzr_sched.allgs->all_prev = g;
    tzr_sched.allgs = g;
    tzr_lock_release(&tzr_sched.allgs_lock);
    return g;
}

/* The scope that counts what `g` spawns: its spawn scope, the scope it is counted in, or the root. */
static tzr_scope *tzr_spawn_scope(tzr_g *g) {
    tzr_scope *scope = g->spawn_scope ? g->spawn_scope : g->scope;
    return scope ? scope : &tzr_root_scope;
}

/* Counts one tzroutine in `scope` before it exists: an after_func timer that fires reserves its
 * tzroutine under the timers' lock, so that a boundary that stops the timers next sees it (TZ05). */
static void tzr_spawn_reserve(tzr_scope *scope) {
    tzr_lock_acquire(&scope->lock);
    scope->live++;
    tzr_lock_release(&scope->lock);
    atomic_fetch_add(&tzr_sched.ngoroutines, 1);
}

/* Counts work that is not a tzroutine in `scope`, whose end waits for it (TZ07: a deadline that
 * expires), and takes it off again, waking the waiter of the scope as the end of a G does. */
static void tzr_scope_hold(tzr_scope *scope) {
    tzr_lock_acquire(&scope->lock);
    scope->live++;
    tzr_lock_release(&scope->lock);
}

static void tzr_scope_release(tzr_scope *scope) {
    tzr_g *waiter = NULL;
    tzr_lock_acquire(&scope->lock);
    if (--scope->live == 0) {
        waiter = scope->waiter;
        scope->waiter = NULL;
    }
    if (waiter) tzr_ready_unlock(waiter, &scope->lock);
    else tzr_lock_release(&scope->lock);
}

/* Starts `code(env)` on a new G counted in `scope` (already counted when `reserved`). It does not
 * ask for the caller's G, so the timer thread spawns without becoming a pseudo-G. */
static void tzr_sysmon_start(void);

static void tzr_spawn_sized(tzr_scope *scope, void (*code)(void *), void *env, uint64_t min_stack_bytes, int reserved) {
    tzr_sysmon_start();
    int cls = tzr_select_class(min_stack_bytes);
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_sched.spawns_by_class[cls], 1, memory_order_relaxed);
#endif
    tzr_g *g = tzr_galloc(cls);
    if (g == NULL) tzr_fatal("cannot allocate a tzroutine stack (out of memory or address space)");
    g->code = code;
    g->env = env;
    g->scope = scope;
    g->id = atomic_fetch_add(&tzr_sched.next_id, 1) + 1;
    g->wait_reason = NULL;
#if !defined(_WIN32)
    g->sp = tzr_initial_frame(g->stack + g->guard_size + g->stack_size, tzr_gstart);
#endif
    if (!reserved) tzr_spawn_reserve(scope);
    atomic_store(&g->status, TZR_G_RUNNABLE);
    tzr_m *m = tzr_this_m();
    if (m != NULL && m->p != NULL) {
        tzr_runqput(m->p, g, 1);
    } else {
        tzr_mutex_lock(&tzr_sched.lock);
        tzr_globrunqput(g);
        tzr_mutex_unlock(&tzr_sched.lock);
    }
    tzr_wakep();
}

static void tzr_spawn(tzr_scope *scope, void (*code)(void *), void *env, int reserved) {
    tzr_spawn_sized(scope, code, env, 0, reserved);
}

TZR_API void tsuzuri_tz_spawn_sized(void (*code)(void *), void *env, uint64_t min_stack_bytes) {
    tzr_start();
    tzr_spawn_sized(tzr_spawn_scope(tzr_current()), code, env, min_stack_bytes, 0);
}

TZR_API void tsuzuri_tz_spawn(void (*code)(void *), void *env) {
    tsuzuri_tz_spawn_sized(code, env, 0);
}

TZR_API void tsuzuri_tz_go(void (*code)(void *), void *env) {
    tsuzuri_tz_spawn_sized(code, env, 0);
}

static void tzr_host_enter(tzr_g *g) {
    if (g->kind != TZR_KIND_THREAD) return;
    if (g->outside) {
        tzr_mutex_lock(&tzr_sched.lock);
        g->outside = 0;
        tzr_sched.npseudo_running++;
        tzr_mutex_unlock(&tzr_sched.lock);
    }
    g->host_depth++;
}

static void tzr_host_leave(tzr_g *g) {
    if (g->kind != TZR_KIND_THREAD) return;
    if (--g->host_depth == 0 && !g->outside) {
        tzr_mutex_lock(&tzr_sched.lock);
        g->outside = 1;
        tzr_sched.npseudo_running--;
        tzr_checkdead();
        tzr_mutex_unlock(&tzr_sched.lock);
    }
}
#endif /* !TZR_JSPI */

/* ---------------------------------------------------------------- scopes */

/* A scope of a boundary (main, an export call, a test, a bench sample, a pool worker's item): the
 * timers made in it are stopped at its end (TZ05). */
TZR_API void *tsuzuri_tz_scope_enter(void) {
    tzr_scope *scope = calloc(1, sizeof *scope);
    if (scope == NULL) tzr_fatal("out of memory");
    scope->boundary = scope;
    tzr_g *g = tzr_current();
    tzr_host_enter(g);
    scope->outer = g->spawn_scope;
    g->spawn_scope = scope;
    return scope;
}

static void tzr_unlock_scope(void *arg) { tzr_lock_release(&((tzr_scope *)arg)->lock); }

/* Waits until every tzroutine spawned in `scope` (and their descendants) has finished. Returns 1
 * when the deadlock detector ended the wait. */
static int tzr_scope_wait(tzr_scope *scope) {
    for (;;) {
        tzr_lock_acquire(&scope->lock);
        if (scope->live == 0) {
            tzr_lock_release(&scope->lock);
            return 0;
        }
        tzr_g *g = tzr_current();
        scope->waiter = g;
        if (tzr_park(tzr_unlock_scope, scope, "end of scope (waiting for tzroutines)")) {
            /* the detector woke it: cancel the wait, unless the last tzroutine ended meanwhile */
            tzr_lock_acquire(&scope->lock);
            if (scope->waiter == g) scope->waiter = NULL;
            int ended = scope->live == 0;
            tzr_lock_release(&scope->lock);
            if (!ended) return 1;
        }
    }
    return 0;
}

TZR_API int32_t tsuzuri_tz_scope_leave(void *opaque) {
    tzr_scope *scope = opaque;
    int doomed = tzr_scope_wait(scope);
    tzr_g *g = tzr_current();
    g->spawn_scope = scope->outer;
    if (!doomed) {
        free(scope);
        tzr_host_leave(g);
    }
    return doomed;
}

static int tzr_boundary_settle(tzr_scope *scope);

/* The end of a boundary: waits for the scope's tzroutines (TZ02), then stops the timers made in it
 * that have not fired, without waiting for them (TZ05). A fired after_func spawns into the scope,
 * and the drop of a stopped one runs code, so it waits again until a pass finds nothing. A deadlock
 * is reported by the detector; the boundary has no source position of its own, so it traps here. */
TZR_API void tsuzuri_tz_boundary_leave(void *opaque) {
    tzr_scope *scope = opaque;
    do {
        if (tzr_scope_wait(scope)) TZR_TRAP();
    } while (tzr_boundary_settle(scope));
    tzr_g *g = tzr_current();
    g->spawn_scope = scope->outer;
    free(scope);
    tzr_host_leave(g);
}

#if !defined(TZR_JSPI) /* tzroutine-jspi.h has its own of these, to tsuzuri_tz_cpu_count */
/* ---------------------------------------------------------------- blocking calls */

static void tzr_sysmon_nudge(void);

#if defined(TZR_CALLBACK_STATS)
#define TZR_CALLBACK_STATS_AVAILABLE 1
static struct {
    _Atomic int64_t fast;
    _Atomic int64_t idle;
    _Atomic int64_t wait;
    _Atomic int64_t wait_ns;
} tzr_cb_stats;
#endif

/* Takes an idle P for the M, or waits until an M gives one back (tzr_pidleput, tzr_serve_pwait).
 * Meanwhile the M counts as running: a P that becomes idle goes to it first. When `callback` is 1
 * (W29), the M joins the urgent front of `pwait` and wakes sysmon inside its periodic sleep. */
static void tzr_acquirep_for(tzr_m *m, int callback) {
    tzr_mutex_lock(&tzr_sched.lock);
    tzr_p *p = tzr_pidleget();
    if (p == NULL) {
        if (callback) {
            tzr_pwait_push_urgent(m);
            tzr_mutex_unlock(&tzr_sched.lock);
            tzr_sysmon_nudge();
        } else {
            tzr_pwait_push(m);
            tzr_mutex_unlock(&tzr_sched.lock);
        }
#if defined(TZR_CALLBACK_STATS)
        int64_t w0 = callback ? tzr_nanotime() : 0;
        if (callback) atomic_fetch_add_explicit(&tzr_cb_stats.wait, 1, memory_order_relaxed);
#endif
        tzr_note_sleep(&m->park);
#if defined(TZR_CALLBACK_STATS)
        if (callback) atomic_fetch_add_explicit(&tzr_cb_stats.wait_ns, tzr_nanotime() - w0, memory_order_relaxed);
#endif
        p = m->nextp;
        m->nextp = NULL;
    } else {
#if defined(TZR_CALLBACK_STATS)
        if (callback) atomic_fetch_add_explicit(&tzr_cb_stats.idle, 1, memory_order_relaxed);
#endif
        tzr_mutex_unlock(&tzr_sched.lock);
    }
    tzr_wirep(m, p);
    /* back from a blocking call or a locked G's wait: its G goes on running here (TZ10) */
    if (m->curg) tzr_p_running(p, m, m->curg);
}

static void tzr_acquirep(tzr_m *m) { tzr_acquirep_for(m, 0); }

/* A P that its M gave up (a blocking call that sysmon took it from, a locked G that waits): to an M
 * that runs what is queued, or to the idle list, where an M back from its call or new work takes it. */
static void tzr_handoffp(tzr_p *p) {
    if (!tzr_runq_empty(p) || atomic_load(&tzr_sched.runq_size) > 0) {
        tzr_startm(p, 0);
        return;
    }
    tzr_mutex_lock(&tzr_sched.lock);
    tzr_pidleput(p);
    /* Scan every ring while holding tzr_sched.lock so a G moving out of the global queue is not missed (GC19). */
    int queued = atomic_load(&tzr_sched.runq_size) > 0;
    for (int i = 0; i < tzr_sched.nprocs && !queued; i++) queued = !tzr_runq_empty(tzr_sched.allp[i]);
    tzr_mutex_unlock(&tzr_sched.lock);
    if (queued) tzr_wakep();
}

/* TZ08: a blocking call of a G (an extern function, or a call of os.c, io.c, net.c or gpu.c that may
 * wait for the OS) lets its P go, as Go's entersyscall does: without a lock, the P is marked SYSCALL
 * and the M keeps it as `oldp`. Sysmon takes a P that has stayed in the same call for one of its
 * rounds (tzr_retake) and hands it to an M that runs what is queued. The M that comes back takes its
 * P again when sysmon has not taken it (a compare-exchange), or an idle one, or waits for one; the G
 * never leaves its M inside the call. Calls nest (a callback's extern), and a pseudo-G, which holds
 * no P, does nothing. */
#if defined(TZR_ASYNC)
static int tzr_async_deliverable(void);
#endif

static void tzr_entersyscall(tzr_m *m) {
#if defined(TZR_ASYNC)
    /* Dekker with tzr_async_kick: either sysmon sees the gate closed and sends nothing, or this sees
     * its kick and waits until the handler took it (sysmon may be descheduled before it sends), so
     * that no SIGURG of sysmon interrupts the call (EINTR, or a nanosleep cut short). Only if the
     * handler can never take it (the program put its own over the runtime's, or blocks SIGURG on
     * this thread) does the M give up its signals and go on. */
    atomic_store_explicit(&m->async_gate, 1, memory_order_seq_cst);
    for (int i = 1; atomic_load_explicit(&m->async_kicks, memory_order_seq_cst) != 0; i++) {
        tzr_os_yield(); /* into the kernel and back: a pending signal is delivered then */
        if (i % 1024 == 0 && !tzr_async_deliverable()) {
            atomic_store_explicit(&m->async_ready, 0, memory_order_relaxed);
            atomic_store_explicit(&m->async_kicks, 0, memory_order_relaxed);
            break;
        }
    }
#endif
    tzr_p *p = m->p;
    m->oldp = p;
    m->p = NULL;
    atomic_fetch_add_explicit(&tzr_sched.nmsys, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&p->syscall_tick, 1, memory_order_relaxed);
    atomic_store_explicit(&p->status, TZR_P_SYSCALL, memory_order_release);
}

static void tzr_exitsyscall_for(tzr_m *m, int callback) {
#if defined(TZR_ASYNC)
    atomic_store_explicit(&m->async_gate, 0, memory_order_release);
#endif
    tzr_p *p = m->oldp;
    m->oldp = NULL;
    atomic_fetch_sub_explicit(&tzr_sched.nmsys, 1, memory_order_relaxed);
    int expected = TZR_P_SYSCALL;
    if (atomic_compare_exchange_strong_explicit(&p->status, &expected, TZR_P_RUNNING, memory_order_acquire,
                                                memory_order_relaxed)) {
#if defined(TZR_CALLBACK_STATS)
        if (callback) atomic_fetch_add_explicit(&tzr_cb_stats.fast, 1, memory_order_relaxed);
#endif
        m->p = p;
        /* The SYSCALL may have been another M's after sysmon took p (ABA): refresh runm/run_lo/run_hi (GC20). */
        if (atomic_load_explicit(&p->runm, memory_order_relaxed) != m) tzr_p_running(p, m, m->curg);
        return;
    }
    /* sysmon took it. The caller reads the call's error number after this (net.c, an extern's C). */
    int saved = errno;
#if defined(_WIN32)
    DWORD last = GetLastError();
#endif
    tzr_acquirep_for(m, callback);
#if defined(_WIN32)
    SetLastError(last);
#endif
    errno = saved;
}

static void tzr_exitsyscall(tzr_m *m) { tzr_exitsyscall_for(m, 0); }

TZR_API void tsuzuri_tz_blocking_enter(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL || m->syscall_depth++ > 0) return;
    tzr_entersyscall(m);
}

TZR_API void tsuzuri_tz_blocking_exit(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL || --m->syscall_depth > 0) return;
    tzr_exitsyscall(m);
}

/* Locking a G to its M (TZ08): it runs only there until the last unlock. tzr_park_locked,
 * tzr_yield_locked and tzr_ready keep it on that M. */
static void tzr_lockm(tzr_m *m, tzr_g *g) {
    if (g->locks++ > 0) return;
    if (!g->note_ready) {
        tzr_note_init(&g->note);
        g->note_ready = 1;
    }
    g->lockedm = m;
}

static void tzr_unlockm(tzr_g *g) {
    if (--g->locks == 0) g->lockedm = NULL;
}

/* The entry and the exit of a callback (`tz.callback.*`) that an extern function or object release
 * (`-dealloc`) calls on a G's thread: when the G is inside a blocking call (`syscall_depth > 0`),
 * the M takes its P again for the callback and the exit goes back into the call; when
 * `syscall_depth == 0` (GD28: release/dealloc on a G that still holds its P), it locks the G to
 * the M and returns -1 so the exit only unlocks. Either way the G stays locked to the M, whose
 * stack holds the host's frames (a wait in the callback sleeps on this thread). Returns 0 when the
 * callback runs elsewhere (a thread of the host, or a pseudo-G), where both do nothing. */
TZR_API int32_t tsuzuri_tz_callback_enter(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) return 0;
    if (m->syscall_depth == 0) {
        tzr_lockm(m, m->curg);
        return -1;
    }
    int32_t depth = m->syscall_depth;
    m->syscall_depth = 0;
    tzr_exitsyscall_for(m, 1);
    tzr_lockm(m, m->curg);
    return depth;
}

TZR_API void tsuzuri_tz_callback_exit(int32_t depth) {
    if (depth == 0) return;
    tzr_m *m = tzr_this_m(); /* the same M: the G was locked to it */
    tzr_unlockm(m->curg);
    if (depth < 0) return;
    tzr_entersyscall(m);
    m->syscall_depth = depth;
}

/* W12: a static callback invoked on a thread that is outside every boundary becomes a boundary of
 * its own so any tzroutines or timers it starts settle before the callback returns; on a thread
 * already inside a boundary (or on a scheduler M), children belong to that enclosing boundary. */
TZR_API void *tsuzuri_tz_callback_scope_enter(void) {
    tzr_g *g = tzr_current();
    if (g->spawn_scope == NULL && g->scope == NULL) {
        return tsuzuri_tz_scope_enter();
    }
    tzr_host_enter(g);
    return NULL;
}

TZR_API void tsuzuri_tz_callback_scope_leave(void *scope) {
    if (scope != NULL) {
        tsuzuri_tz_boundary_leave(scope);
        return;
    }
    tzr_g *g = tzr_tls_pseudo;
    if (g != NULL) tzr_host_leave(g);
}

/* Routine.with_locked_thread (TZ08 Phase 3): the calling G stays on its M's thread from the lock to
 * the unlock, for host APIs bound to a thread. A pseudo-G is its thread already. */
TZR_API void tsuzuri_tz_lock_thread(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) return;
#if defined(_WIN32)
    if (m->curg->fiber != NULL && !m->curg->fiber_guaranteed) {
        tzr_lock_stack_guarantee(m->curg->stack_size);
        m->curg->fiber_guaranteed = 1;
    }
#endif
    tzr_lockm(m, m->curg);
}

TZR_API void tsuzuri_tz_unlock_thread(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) return;
    tzr_unlockm(m->curg);
}

static _Atomic uint64_t tzr_anchor_next_tid = 1;
static _Thread_local uint64_t tzr_tls_anchor_tid;

static TZR_NOINLINE uint64_t tzr_anchor_thread_id(void) {
    uint64_t id = tzr_tls_anchor_tid;
    if (id == 0) {
        id = atomic_fetch_add_explicit(&tzr_anchor_next_tid, 1, memory_order_relaxed);
        tzr_tls_anchor_tid = id;
    }
    return id;
}

static TZR_NOINLINE uint64_t tzr_anchor_pin_current(void) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) return 0;
    tzr_lockm(m, m->curg);
    return m->curg->id;
}

static TZR_NOINLINE void tzr_anchor_unpin_current(uint64_t gid) {
    if (gid == 0) return;
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL || m->curg->id != gid || m->curg->locks == 0) return;
    tzr_unlockm(m->curg);
}

static TZR_NOINLINE void tzr_anchor_overflow(void) {
    static const char msg[] = "Tsuzuri runtime: too many live anchors\n";
    tzr_report(msg, sizeof msg - 1);
    TZR_TRAP();
}

/* ---------------------------------------------------------------- asynchronous preemption (TZ10 Phase 2) */

/* A G that keeps running generated code without passing a check (a loop without calls) for 10 ms
 * after sysmon's request gets a SIGURG on its M (tzr_async_kick). The handler runs on the M's
 * alternate stack and stops the G only when it is in generated code, which the compiler puts in its
 * own section (__TEXT,__tz_text on Mach-O, tz_text on ELF): never in the runtime, the C library or
 * a host's code, which may hold a lock or a thread's storage. Tsuzuri has no garbage collector, so
 * any instruction of generated code is a safe point: nothing scans its stack, and the generated code
 * keeps no lock of the runtime and no address of a thread's storage (src/llvm_preempt.rs).
 *
 * The handler (tzr_async_stop) copies the whole interrupted context, as the kernel saved it (every
 * general register, the flags, the floating-point and vector state with its control and status
 * registers), into a frame on the G's own stack below the red zone, and returns into
 * tzr_async_entry as if the G had called it. That function runs in normal context: it yields (as a
 * check does) and then raises SIGURG on its own thread, whose handler (tzr_async_resume) puts the
 * saved context back into the signal frame, so that the kernel's return restores all of it exactly,
 * on whichever thread the G runs by then. Two signals, but no register has to be free for the jump
 * back, which AArch64 code never leaves. A context that cannot be saved whole (SME state, live SVE
 * vectors too long for the records of a frame, a frame of another shape than the probe at the start
 * saw, AMX state) is not stopped; Phase 1's checks and sysmon's next request remain. */
#if defined(TZR_ASYNC)
static int tzr_trap_boundary(void);
#if defined(__APPLE__)
#include <sys/ucontext.h>
extern const char tzr_text_start[] __asm("section$start$__TEXT$__tz_text");
extern const char tzr_text_end[] __asm("section$end$__TEXT$__tz_text");
#else
#include <ucontext.h>
extern const char __start_tz_text[] __attribute__((weak, visibility("hidden")));
extern const char __stop_tz_text[] __attribute__((weak, visibility("hidden")));
#define tzr_text_start __start_tz_text
#define tzr_text_end __stop_tz_text
#endif

#define TZR_ASYNC_REDZONE 128            /* x86-64 System V, and Apple's arm64 */
#define TZR_ASYNC_STATE (12 * 1024)       /* the most bytes of a saved context */
#define TZR_ASYNC_BUDGET (8 * 1024)       /* the stack that tzr_async_entry may use below the frame */
#define TZR_ASYNC_MARGIN (8 * 1024)       /* left above the guard */
#define TZR_ASYNC_MAGIC 0x545a313050726565ULL

typedef struct tzr_async_frame {
    uint64_t magic;
    uint64_t size;      /* bytes of `state` */
    uintptr_t pc, sp;   /* where the G was stopped */
    uint64_t shape;     /* tzr_async_measure's */
    unsigned char pad[24];
    unsigned char state[]; /* 64-byte aligned */
} tzr_async_frame;

static struct {
    _Atomic int enabled;
    _Atomic int probing;
    pthread_t prober;         /* the thread of sysmon, while it probes */
    _Atomic uint64_t probed;  /* the shape of a context that the thread of sysmon saw, 0: unusable */
    _Atomic uint64_t signals; /* sent by sysmon */
    _Atomic uint64_t stopped; /* stops in generated code */
    _Atomic uint64_t refused; /* in generated code, but not saved */
    _Atomic uint64_t yielded; /* yields of tzr_async_entry */
} tzr_async;
static struct sigaction tzr_async_previous;
static _Atomic int tzr_async_oneshot; /* the previous handler had SA_RESETHAND, and it has run */

#if defined(__linux__) && defined(__aarch64__)
/* The records of the floating-point and vector state after the registers of the kernel's frame
 * (arch/arm64/include/uapi/asm/sigcontext.h). */
enum { TZR_FPSIMD_MAGIC = 0x46508001, TZR_ESR_MAGIC = 0x45535201, TZR_SVE_MAGIC = 0x53564501,
       TZR_TPIDR2_MAGIC = 0x54504902, TZR_FPSIMD_SIZE = 528, TZR_SVE_FLAG_SM = 1 };
#if defined(FPSIMD_MAGIC)
_Static_assert(FPSIMD_MAGIC == TZR_FPSIMD_MAGIC && ESR_MAGIC == TZR_ESR_MAGIC && SVE_MAGIC == TZR_SVE_MAGIC,
               "the kernel's record magics");
_Static_assert(offsetof(struct sve_context, vl) == 8, "the vector length of the kernel's SVE record");
#endif
#if defined(SVE_SIG_FLAG_SM)
_Static_assert(SVE_SIG_FLAG_SM == TZR_SVE_FLAG_SM && offsetof(struct sve_context, flags) == 10,
               "the kernel's flag of SME's streaming mode in the SVE record");
#endif
#if defined(TPIDR2_MAGIC)
_Static_assert(TPIDR2_MAGIC == TZR_TPIDR2_MAGIC, "the kernel's TPIDR2 record magic");
#endif
#define TZR_GREGS_BYTES (34 * 8) /* regs[31], sp, pc, pstate */
_Static_assert(offsetof(mcontext_t, pstate) - offsetof(mcontext_t, regs) == 33 * 8, "regs, sp, pc and pstate in a row");
/* The bytes of the records of a frame, through the header of the end record, or 0 when one of them
 * holds state that the frame of another thread could not take back: SME's streaming mode or ZA (whose
 * record is unknown here), an extra record (live SVE vectors too long for `__reserved`; 512 bits
 * fit), or an unknown record. The kernel puts the SVE registers into the frame of a thread that used
 * them since its last system call (the C library's string functions do), and at sigreturn it takes
 * them from the records that the frame holds then: the records go to the frame of the resume whole,
 * which takes them when its SVE vector length, `vl` (0 without SVE), is the same. */
static size_t tzr_async_records(mcontext_t *mc, uint16_t *vl) {
    unsigned char *base = (unsigned char *)mc->__reserved;
    size_t end = sizeof mc->__reserved, at = 0;
    int fpsimd = 0;
    *vl = 0;
    while (at + 8 <= end) {
        uint32_t magic, size;
        memcpy(&magic, base + at, 4);
        memcpy(&size, base + at + 4, 4);
        if (magic == 0) return size == 0 && fpsimd ? at + 8 : 0;
        if (size < 8 || size > end - at) return 0;
        if (magic == TZR_FPSIMD_MAGIC) {
            if (size != TZR_FPSIMD_SIZE) return 0;
            fpsimd = 1;
        } else if (magic == TZR_SVE_MAGIC) {
            uint16_t flags;
            if (size < 16) return 0;
            memcpy(vl, base + at + 8, 2);
            memcpy(&flags, base + at + 10, 2);
            if (flags & TZR_SVE_FLAG_SM) return 0;
        } else if (magic != TZR_ESR_MAGIC && magic != TZR_TPIDR2_MAGIC) {
            return 0;
        }
        at += size;
    }
    return 0;
}
#elif defined(__linux__) && defined(__x86_64__)
#define TZR_GREGS_BYTES (NGREG * 8)
/* The bytes of the kernel's floating-point area (the FXSAVE image, and the XSAVE one with its end
 * marker when the software bytes say so), or 0 when it holds AMX state, which a frame of another
 * thread may not have room for. */
static size_t tzr_async_fpbytes(const unsigned char *fp) {
    uint32_t magic1, xstate;
    memcpy(&magic1, fp + 464, 4);
    if (magic1 != 0x46505853u) return 512;
    memcpy(&xstate, fp + 480, 4);
    uint64_t features;
    memcpy(&features, fp + 512, 8);
    if (features & (3ull << 17)) return 0;
    uint32_t magic2;
    memcpy(&magic2, fp + xstate, 4);
    return magic2 == 0x46505845u ? (size_t)xstate + 4 : 0;
}
#endif

/* The size of the saved context of `uc`, or 0 when it cannot be saved whole. `shape` gets what it must
 * have in common with the probe's context and with the frame that it is written back to (0 with a size
 * of 0): its size, or on Linux aarch64, whose records grow with live SVE registers and go to that frame
 * whole, the SVE vector length plus one. */
__attribute__((no_sanitize("address"))) static size_t tzr_async_measure(ucontext_t *uc, uint64_t *shape) {
#if defined(__APPLE__)
    size_t size = uc->uc_mcsize > 0 && uc->uc_mcsize <= TZR_ASYNC_STATE ? (size_t)uc->uc_mcsize : 0;
    *shape = size;
#elif defined(__aarch64__)
    uint16_t vl;
    size_t records = tzr_async_records(&uc->uc_mcontext, &vl);
    size_t size = records ? TZR_GREGS_BYTES + records : 0;
    *shape = records ? (uint64_t)vl + 1 : 0;
#else
    size_t fp = uc->uc_mcontext.fpregs ? tzr_async_fpbytes((const unsigned char *)uc->uc_mcontext.fpregs) : 0;
    size_t size = fp && TZR_GREGS_BYTES + fp <= TZR_ASYNC_STATE ? TZR_GREGS_BYTES + fp : 0;
    *shape = size;
#endif
    return size;
}

__attribute__((no_sanitize("address"))) static void tzr_async_copy(void *to, const void *from, size_t size) {
    volatile unsigned char *t = to;
    const volatile unsigned char *f = from;
    for (size_t i = 0; i < size; i++) t[i] = f[i];
}

/* Copies the context of `uc` (measured as `size`) to `state`. */
__attribute__((no_sanitize("address"))) static void tzr_async_save(ucontext_t *uc, unsigned char *state, size_t size) {
#if defined(__APPLE__)
    tzr_async_copy(state, uc->uc_mcontext, size);
#elif defined(__aarch64__)
    tzr_async_copy(state, &uc->uc_mcontext.regs[0], TZR_GREGS_BYTES);
    tzr_async_copy(state + TZR_GREGS_BYTES, uc->uc_mcontext.__reserved, size - TZR_GREGS_BYTES);
#else
    tzr_async_copy(state, uc->uc_mcontext.gregs, TZR_GREGS_BYTES);
    tzr_async_copy(state + TZR_GREGS_BYTES, uc->uc_mcontext.fpregs, size - TZR_GREGS_BYTES);
#endif
}

/* Puts the context that `frame` saved back into `uc`; 0 when its frame has another shape. */
__attribute__((no_sanitize("address"))) static int tzr_async_load(ucontext_t *uc, const tzr_async_frame *frame) {
    const unsigned char *state = frame->state;
    size_t size = frame->size;
    uint64_t shape;
    if (tzr_async_measure(uc, &shape) == 0 || shape != frame->shape) return 0;
#if defined(__APPLE__)
    tzr_async_copy(uc->uc_mcontext, state, size);
#elif defined(__aarch64__)
    tzr_async_copy(&uc->uc_mcontext.regs[0], state, TZR_GREGS_BYTES);
    tzr_async_copy(uc->uc_mcontext.__reserved, state + TZR_GREGS_BYTES, size - TZR_GREGS_BYTES);
#else
    tzr_async_copy(uc->uc_mcontext.gregs, state, TZR_GREGS_BYTES);
    tzr_async_copy(uc->uc_mcontext.fpregs, state + TZR_GREGS_BYTES, size - TZR_GREGS_BYTES);
#endif
    return 1;
}

#if defined(__APPLE__) && defined(__aarch64__)
#define TZR_UC_PC(uc) ((uc)->uc_mcontext->__ss.__pc)
#define TZR_UC_SP(uc) ((uc)->uc_mcontext->__ss.__sp)
#elif defined(__APPLE__)
#define TZR_UC_PC(uc) ((uc)->uc_mcontext->__ss.__rip)
#define TZR_UC_SP(uc) ((uc)->uc_mcontext->__ss.__rsp)
#elif defined(__aarch64__)
#define TZR_UC_PC(uc) ((uc)->uc_mcontext.pc)
#define TZR_UC_SP(uc) ((uc)->uc_mcontext.sp)
#else
#define TZR_UC_PC(uc) ((uc)->uc_mcontext.gregs[REG_RIP])
#define TZR_UC_SP(uc) ((uc)->uc_mcontext.gregs[REG_RSP])
#endif

static void tzr_async_entry(tzr_async_frame *frame) __attribute__((noreturn, noinline, used));

/* Makes the stopped G call tzr_async_entry(frame) when the handler returns: the first argument, a
 * return address that is the stopped instruction (for a debugger's backtrace; the function never
 * returns), no BTI branch type and no direction flag (C's convention). */
__attribute__((no_sanitize("address"))) static void tzr_async_redirect(ucontext_t *uc, tzr_async_frame *frame) {
    uintptr_t pc = (uintptr_t)TZR_UC_PC(uc);
#if defined(__APPLE__) && defined(__aarch64__)
    uc->uc_mcontext->__ss.__x[0] = (uintptr_t)frame;
    uc->uc_mcontext->__ss.__lr = pc;
    uc->uc_mcontext->__ss.__sp = (uintptr_t)frame;
    uc->uc_mcontext->__ss.__cpsr &= ~(3u << 10);
    uc->uc_mcontext->__ss.__pc = (uintptr_t)tzr_async_entry;
#elif defined(__APPLE__)
    uintptr_t *slot = (uintptr_t *)frame - 1;
    *slot = pc;
    uc->uc_mcontext->__ss.__rdi = (uintptr_t)frame;
    uc->uc_mcontext->__ss.__rsp = (uintptr_t)slot;
    uc->uc_mcontext->__ss.__rflags &= ~(1ull << 10);
    uc->uc_mcontext->__ss.__rip = (uintptr_t)tzr_async_entry;
#elif defined(__aarch64__)
    uc->uc_mcontext.regs[0] = (uintptr_t)frame;
    uc->uc_mcontext.regs[30] = pc;
    uc->uc_mcontext.sp = (uintptr_t)frame;
    uc->uc_mcontext.pstate &= ~(3ull << 10);
    uc->uc_mcontext.pc = (uintptr_t)tzr_async_entry;
#else
    uintptr_t *slot = (uintptr_t *)frame - 1;
    *slot = pc;
    uc->uc_mcontext.gregs[REG_RDI] = (greg_t)(uintptr_t)frame;
    uc->uc_mcontext.gregs[REG_RSP] = (greg_t)(uintptr_t)slot;
    uc->uc_mcontext.gregs[REG_EFL] &= ~(greg_t)(1 << 10);
    uc->uc_mcontext.gregs[REG_RIP] = (greg_t)(uintptr_t)tzr_async_entry;
#endif
}

/* The first signal: stops a G that runs generated code on the stack of a P that sysmon armed.
 * Returns 0 when the signal is not this runtime's to handle. */
__attribute__((no_sanitize("address"))) static int tzr_async_stop(ucontext_t *uc) {
    uintptr_t pc = (uintptr_t)TZR_UC_PC(uc), sp = (uintptr_t)TZR_UC_SP(uc);
    if (pc < (uintptr_t)tzr_text_start || pc >= (uintptr_t)tzr_text_end) return 0;
    for (int i = 0; i < tzr_sched.nprocs; i++) {
        tzr_p *p = tzr_sched.allp[i];
        if (!atomic_load_explicit(&p->async_armed, memory_order_acquire)) continue;
        uintptr_t lo = atomic_load_explicit(&p->run_lo, memory_order_relaxed);
        uintptr_t hi = atomic_load_explicit(&p->run_hi, memory_order_relaxed);
        if (lo == 0 || sp <= lo || sp > hi) continue;
        atomic_store_explicit(&p->async_armed, 0, memory_order_relaxed);
        uint64_t shape;
        size_t size = tzr_async_measure(uc, &shape);
        uintptr_t at = (sp - TZR_ASYNC_REDZONE - sizeof(tzr_async_frame) - size) & ~(uintptr_t)63;
        if (size == 0 || shape != atomic_load_explicit(&tzr_async.probed, memory_order_relaxed)
            || at < lo + TZR_ASYNC_MARGIN + TZR_ASYNC_BUDGET) {
            atomic_fetch_add_explicit(&tzr_async.refused, 1, memory_order_relaxed);
            return 1;
        }
        tzr_async_frame *frame = (tzr_async_frame *)at;
        frame->magic = TZR_ASYNC_MAGIC;
        frame->size = size;
        frame->pc = pc;
        frame->sp = sp;
        frame->shape = shape;
        tzr_async_save(uc, frame->state, size);
        tzr_async_redirect(uc, frame);
        atomic_fetch_add_explicit(&tzr_async.stopped, 1, memory_order_relaxed);
        return 1;
    }
    return 0;
}

__attribute__((noreturn)) static void tzr_async_lost(void) {
    static const char message[] = "Tsuzuri runtime: a preempted tzroutine cannot be resumed\n";
#if defined(__APPLE__) && defined(TZ_REPORT_OSLOG)
    if (tsuzuri_report_to_log()) {
        tsuzuri_report_whole(1, message, (int64_t)(sizeof message - 1));
        abort();
    }
#endif
    (void)!write(2, message, sizeof message - 1);
    abort();
}

/* The second signal: raised by tzr_async_entry on its own thread, whose interrupted stack pointer is
 * just below the frame that it resumes. Returns 0 for any other signal. */
__attribute__((no_sanitize("address"))) static int tzr_async_resume(ucontext_t *uc) {
    uintptr_t sp = (uintptr_t)TZR_UC_SP(uc);
    for (tzr_m *m = atomic_load_explicit(&tzr_sched.allm, memory_order_acquire); m;
         m = atomic_load_explicit(&m->all_next, memory_order_relaxed)) {
        tzr_async_frame *frame = atomic_load_explicit(&m->async_resume, memory_order_relaxed);
        if (frame == NULL || sp >= (uintptr_t)frame || (uintptr_t)frame - sp > TZR_ASYNC_BUDGET) continue;
        /* the frame is published before tzr_async_entry sends its signal: one that comes in between
         * is someone else's, and the entry's own comes after it (this thread, so no ordering) */
        if (!atomic_exchange_explicit(&m->async_self, 0, memory_order_relaxed)) return 0;
        if (frame->magic != TZR_ASYNC_MAGIC || !tzr_async_load(uc, frame)) tzr_async_lost();
        frame->magic = 0;
        atomic_store_explicit(&m->async_resume, NULL, memory_order_relaxed);
        return 1;
    }
    return 0;
}

/* Takes the kicks that sysmon sent to the M of this thread (found without TLS): whether this SIGURG
 * is sysmon's, even when the G cannot be stopped where it is (in the runtime or the C library). */
__attribute__((no_sanitize("address"))) static int tzr_async_kicked(void) {
    pthread_t self = pthread_self();
    for (tzr_m *m = atomic_load_explicit(&tzr_sched.allm, memory_order_acquire); m;
         m = atomic_load_explicit(&m->all_next, memory_order_relaxed)) {
        if (pthread_equal(m->thread, self)) return atomic_exchange_explicit(&m->async_kicks, 0, memory_order_acquire) > 0;
    }
    return 0;
}

__attribute__((no_sanitize("address"))) static void tzr_async_handler(int sig, siginfo_t *info, void *context) {
    ucontext_t *uc = context;
    if (atomic_load_explicit(&tzr_async.probing, memory_order_acquire) && pthread_equal(pthread_self(), tzr_async.prober)) {
        uint64_t shape;
        (void)tzr_async_measure(uc, &shape);
        atomic_store_explicit(&tzr_async.probed, shape, memory_order_relaxed);
        return;
    }
    if (tzr_async_resume(uc)) {
        /* a kick of sysmon that this signal brought as well was for the G that goes on now: taken,
         * or later kicks would wait for a signal that its handler never takes */
        (void)tzr_async_kicked();
        return;
    }
    /* Only a kick of sysmon stops a G (a SIGURG of the program's own can find a P still armed), and
     * it is taken even when the G cannot be stopped where it is. A kick that sysmon counts while a
     * handler runs, before it sends the signal, can go to this handler, and its signal then reaches
     * the previous handler instead of one of the program's: as many reach it either way. */
    if (tzr_async_kicked()) {
        (void)tzr_async_stop(uc);
        return;
    }
    /* Not this runtime's: whoever had SIGURG before. Its default is to ignore it. */
    /* SIG_DFL and SIG_IGN are dispositions whatever the flags say (they share the union with
     * sa_sigaction): neither is called */
    if (tzr_async_previous.sa_handler == SIG_DFL || tzr_async_previous.sa_handler == SIG_IGN) return;
    /* SA_RESETHAND: once, then the default (SIGURG's ignores it), as the kernel would have done */
    if ((tzr_async_previous.sa_flags & SA_RESETHAND)
        && atomic_exchange_explicit(&tzr_async_oneshot, 1, memory_order_relaxed))
        return;
    /* with the signals that its own action blocked while it runs, and SIGURG itself unblocked if it
     * asked for SA_NODEFER (this handler runs with it blocked) */
    sigset_t saved;
    pthread_sigmask(SIG_BLOCK, &tzr_async_previous.sa_mask, &saved);
    if ((tzr_async_previous.sa_flags & SA_NODEFER) && sigismember(&tzr_async_previous.sa_mask, SIGURG) != 1) {
        sigset_t urgent;
        sigemptyset(&urgent);
        sigaddset(&urgent, SIGURG);
        pthread_sigmask(SIG_UNBLOCK, &urgent, NULL);
    }
    if (tzr_async_previous.sa_flags & SA_SIGINFO) tzr_async_previous.sa_sigaction(sig, info, context);
    else tzr_async_previous.sa_handler(sig);
    pthread_sigmask(SIG_SETMASK, &saved, NULL);
}

/* Whether a SIGURG sent to this thread now reaches tzr_async_handler (tzr_entersyscall). */
static int tzr_async_deliverable(void) {
    struct sigaction now;
    sigset_t mask;
    if (sigaction(SIGURG, NULL, &now) != 0 || pthread_sigmask(SIG_BLOCK, NULL, &mask) != 0) return 0;
    return (now.sa_flags & SA_SIGINFO) && now.sa_sigaction == tzr_async_handler && sigismember(&mask, SIGURG) != 1;
}

#if defined(TZR_ASAN)
void __asan_handle_no_return(void);
#endif

/* What the stopped G runs, on its own stack below its saved context: a yield, unless the G may not
 * move (inside a trap boundary, whose frame is its thread's, or in a blocking call), then the
 * resume. Its frames are left behind when the second signal returns into the generated code. */
static void tzr_async_entry(tzr_async_frame *frame) {
    tzr_m *m = tzr_this_m();
    if (m != NULL && m->curg != NULL && m->p != NULL && m->syscall_depth == 0 && !tzr_trap_boundary()) {
        tzr_preempt_clear(m->p);
        atomic_fetch_add_explicit(&tzr_async.yielded, 1, memory_order_relaxed);
        int saved = tzr_errno_get();
        tsuzuri_tz_yield();
        tzr_errno_set(saved);
        m = tzr_this_m(); /* R2: maybe another M */
    }
    if (m == NULL) tzr_async_lost();
#if defined(TZR_ASAN)
    __asan_handle_no_return();
#endif
    atomic_store_explicit(&m->async_resume, frame, memory_order_relaxed);
    atomic_store_explicit(&m->async_self, 1, memory_order_relaxed);
    atomic_signal_fence(memory_order_seq_cst);
    pthread_kill(pthread_self(), SIGURG);
    tzr_async_lost();
}

/* An M takes SIGURG, on an alternate stack (stack.c's when it is linked, else one of its own). */
static void tzr_async_thread(tzr_m *m) {
    m->thread = pthread_self();
    /* listed for the handlers once its thread is known: the release publishes it with the M */
    tzr_m *head = atomic_load_explicit(&tzr_sched.allm, memory_order_relaxed);
    do atomic_store_explicit(&m->all_next, head, memory_order_relaxed);
    while (!atomic_compare_exchange_weak_explicit(&tzr_sched.allm, &head, m, memory_order_release, memory_order_relaxed));
    /* Without an alternate stack the handler would run on the stack of the G that it stops, where the
     * copy of the context could overwrite the kernel's own frame: such an M keeps the checks only. */
    stack_t current;
    int ready = 0;
    if (sigaltstack(NULL, &current) == 0) {
        if (!(current.ss_flags & SS_DISABLE)) {
            ready = 1; /* stack.c's */
        } else {
            stack_t alternate = {.ss_sp = malloc(64 * 1024), .ss_size = 64 * 1024, .ss_flags = 0};
            if (alternate.ss_sp != NULL && sigaltstack(&alternate, NULL) == 0) ready = 1;
            else free(alternate.ss_sp);
        }
    }
    atomic_store_explicit(&m->async_ready, ready, memory_order_release);
    sigset_t urgent;
    sigemptyset(&urgent);
    sigaddset(&urgent, SIGURG);
    pthread_sigmask(SIG_UNBLOCK, &urgent, NULL);
}

/* On the thread of sysmon, once: the handler, and a probe of the shape of a context (a frame of a
 * thread whose state is larger, AVX-512 on an Intel Mac, AMX on Linux, or whose SVE vector length is
 * another on Linux aarch64, is refused; with SME, whose record every frame has, nothing is stopped).
 * Without generated code in the section (an empty range) nothing is stopped and no signal is sent. */
static void tzr_async_init(void) {
    if ((uintptr_t)tzr_text_start >= (uintptr_t)tzr_text_end) return;
    /* A handler that the program had keeps its system calls' behavior for its own signals: restarted
     * only if it asked for that. Without one (SIGURG is ignored by default, so nothing was ever
     * interrupted) they restart. Sysmon signals only Ms that run a G outside a blocking call. */
    struct sigaction before;
    if (sigaction(SIGURG, NULL, &before) != 0) return;
    int handled = before.sa_handler != SIG_DFL && before.sa_handler != SIG_IGN;
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_sigaction = tzr_async_handler;
    action.sa_flags = SA_SIGINFO | SA_ONSTACK | (handled ? before.sa_flags & SA_RESTART : SA_RESTART);
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGURG, &action, &tzr_async_previous) != 0) return;
    sigset_t urgent;
    sigemptyset(&urgent);
    sigaddset(&urgent, SIGURG);
    pthread_sigmask(SIG_UNBLOCK, &urgent, NULL);
    tzr_async.prober = pthread_self();
    atomic_store_explicit(&tzr_async.probing, 1, memory_order_release);
    raise(SIGURG);
    atomic_store(&tzr_async.probing, 0);
    if (atomic_load(&tzr_async.probed) != 0) atomic_store_explicit(&tzr_async.enabled, 1, memory_order_release);
}
#endif

#if defined(TZR_ASYNC) && !defined(TZR_KICK_PAUSE)
#define TZR_KICK_PAUSE() ((void)0)
#endif

/* Sysmon: the G of p did not answer the request of 10 ms ago. */
static void tzr_async_kick(tzr_p *p) {
#if defined(TZR_ASYNC)
    if (!atomic_load_explicit(&tzr_async.enabled, memory_order_acquire)) return;
    tzr_m *m = atomic_load_explicit(&p->runm, memory_order_acquire);
    if (m == NULL || !atomic_load_explicit(&m->async_ready, memory_order_acquire)
        || atomic_load_explicit(&p->run_lo, memory_order_relaxed) == 0)
        return;
    atomic_store_explicit(&p->async_armed, 1, memory_order_release);
    /* One signal for the kicks that its handler has not taken: a SIGURG that is pending already
     * takes them all, and a second would reach the handler with none, as if it were someone else's.
     * Counted before the gate is read (Dekker with tzr_entersyscall): an M in a blocking call gets
     * no signal. */
    int before = atomic_fetch_add_explicit(&m->async_kicks, 1, memory_order_seq_cst);
    if (atomic_load_explicit(&m->async_gate, memory_order_seq_cst)) {
        /* this kick back, unless a handler took the kicks meanwhile (never below 0) */
        int kicks = atomic_load_explicit(&m->async_kicks, memory_order_relaxed);
        while (kicks > 0 && !atomic_compare_exchange_weak_explicit(&m->async_kicks, &kicks, kicks - 1,
                                                                   memory_order_relaxed, memory_order_relaxed)) {
        }
        return;
    }
    if (before != 0) return;
    TZR_KICK_PAUSE(); /* tests: sysmon descheduled between the gate and the signal */
    atomic_fetch_add_explicit(&tzr_async.signals, 1, memory_order_relaxed);
    pthread_kill(m->thread, SIGURG);
#else
    (void)p;
#endif
}

/* ---------------------------------------------------------------- sysmon (TZ08) */

/* One thread, started by the first spawn, that takes the P of a blocking call (tzr_retake). It looks
 * every 20 µs, twice as long after 50 rounds that did nothing, up to 10 ms, and back to 20 µs after
 * a round that did something (Go's sysmon); on Windows the periodic wait is bounded below by the OS
 * high-resolution timer, or by the timer tick when unavailable (W34). While every P is idle nothing
 * can need it, so it sleeps until a P is taken again (tzr_pidleget kicks it). */
#define TZR_SYSMON_MIN 20000           /* ns */
#define TZR_SYSMON_MAX 10000000        /* ns */
#define TZR_SYSCALL_LONG 10000000      /* ns: a call this long gives its P up even with nothing queued */

static struct {
    tzr_mutex lock;
    tzr_cond wake;
    tzr_once once;
    _Atomic int started;
    _Atomic int parked;
    int nudged;
} tzr_sysmon_state = {
    .lock = TZR_MUTEX_INIT,
#if !defined(__linux__)
    .wake = TZR_COND_INIT, /* Linux initializes it with the monotonic clock (tzr_timer_cond_init) */
#endif
    .once = TZR_ONCE_INIT,
};

static void tzr_sysmon_start(void);

static void tzr_sysmon_kick(void) {
    if (!atomic_load(&tzr_sysmon_state.parked)) return;
    tzr_mutex_lock(&tzr_sysmon_state.lock);
    atomic_store(&tzr_sysmon_state.parked, 0);
    tzr_cond_signal(&tzr_sysmon_state.wake);
    tzr_mutex_unlock(&tzr_sysmon_state.lock);
}

/* W29: wakes sysmon even inside its periodic wait (condition variable or Windows high-resolution
 * waitable timer + wake event) so `tzr_preempt_scan` asks a running P to yield for an urgent callback. */
static void tzr_sysmon_nudge(void) {
    tzr_sysmon_start();
    tzr_mutex_lock(&tzr_sysmon_state.lock);
    tzr_sysmon_state.nudged = 1;
    atomic_store(&tzr_sysmon_state.parked, 0);
    tzr_cond_signal(&tzr_sysmon_state.wake);
#if defined(_WIN32)
    tzr_hires_wake(&tzr_sysmon_wait_state);
#endif
    tzr_mutex_unlock(&tzr_sysmon_state.lock);
}

/* Takes each P that has been in the same blocking call since the last round, unless nothing is
 * queued on it, another P or a spinning M can take new work, and the call is younger than 10 ms
 * (Go's retake): such a P is left to its M, which saves the handoff of a short call. */
static int tzr_retake(int64_t now) {
    int took = 0;
    for (int i = 0; i < tzr_sched.nprocs; i++) {
        tzr_p *p = tzr_sched.allp[i];
        if (atomic_load_explicit(&p->status, memory_order_acquire) != TZR_P_SYSCALL) continue;
        uint32_t tick = atomic_load_explicit(&p->syscall_tick, memory_order_relaxed);
        if (tick != p->sysmon_tick) {
            p->sysmon_tick = tick;
            p->sysmon_when = now;
            continue;
        }
        if (tzr_runq_empty(p) && atomic_load(&tzr_sched.npidle) + atomic_load(&tzr_sched.nmspinning) > 0
            && now - p->sysmon_when < TZR_SYSCALL_LONG)
            continue;
        int expected = TZR_P_SYSCALL;
        if (!atomic_compare_exchange_strong_explicit(&p->status, &expected, TZR_P_IDLE, memory_order_acq_rel,
                                                     memory_order_relaxed))
            continue; /* its M came back first */
        tzr_handoffp(p);
        took = 1;
    }
    return took;
}

/* TZ10 Phase 1: asks each P whose G has run for 10 ms (the same schedtick in two rounds that far
 * apart, D3) while other work waits for it to give it up. The request is the P's, not the G's: a G may end and be freed while
 * sysmon looks, a P never is. The G sees it at its next check (tsuzuri_tz_preempt_check) and
 * yields to the end of the global run queue (D6). A G that does not answer is asked again 10 ms
 * later. Returns 1 when it asked. */
#define TZR_PREEMPT_AFTER 10000000 /* ns */
static int tzr_preempt_scan(int64_t now) {
    int asked = 0;
    int urgent_need = atomic_load(&tzr_sched.npwait_urgent) > 0 && atomic_load(&tzr_sched.npidle) == 0;
    int urgent_asked = 0;
    tzr_p *urgent_candidate = NULL;
    int64_t urgent_oldest = 0;
    for (int i = 0; i < tzr_sched.nprocs; i++) {
        tzr_p *p = tzr_sched.allp[i];
        uint32_t tick = atomic_load_explicit(&p->schedtick, memory_order_relaxed);
        if (atomic_load_explicit(&p->status, memory_order_relaxed) != TZR_P_RUNNING
            || atomic_load_explicit(&p->runm, memory_order_relaxed) == NULL) {
            tzr_preempt_clear(p); /* nothing runs there to answer */
            p->seen_tick = tick;
            p->seen_at = now;
            continue;
        }
        if (tick != p->seen_tick) {
            p->seen_tick = tick;
            p->seen_at = now;
            if (urgent_need && !atomic_load_explicit(&p->preempt, memory_order_relaxed)
                && (urgent_candidate == NULL || p->seen_at < urgent_oldest)) {
                urgent_candidate = p;
                urgent_oldest = p->seen_at;
            }
            continue;
        }
        if (urgent_need && !atomic_load_explicit(&p->preempt, memory_order_relaxed)
            && (urgent_candidate == NULL || p->seen_at < urgent_oldest)) {
            urgent_candidate = p;
            urgent_oldest = p->seen_at;
        }
        if (now - p->seen_at < TZR_PREEMPT_AFTER) continue;
        /* Only for work that waits for this P: its own queue, or the global queue or an M back from
         * a blocking call while no P is idle (an idle P takes those). A G that computes alone keeps
         * its P, with no yield and no signal. */
        if (tzr_runq_empty(p) && atomic_load(&tzr_sched.npwait) == 0
            && (atomic_load(&tzr_sched.runq_size) == 0 || atomic_load(&tzr_sched.npidle) > 0))
            continue;
        p->seen_at = now;
        if (!tzr_preempt_ask(p)) tzr_async_kick(p); /* Phase 2: asked 10 ms ago, and no check answered */
        if (p == urgent_candidate) urgent_asked = 1;
        asked = 1;
    }
    /* W29 D2: when an urgent callback waits and no P is idle, ask the longest-running un-asked P
     * immediately instead of waiting up to 10 ms (`TZR_PREEMPT_AFTER`). */
    if (urgent_need && !urgent_asked && urgent_candidate != NULL
        && atomic_load(&tzr_sched.npwait_urgent) > 0 && atomic_load(&tzr_sched.npidle) == 0) {
        if (tzr_preempt_ask(urgent_candidate)) asked = 1;
    }
    return asked;
}

static void *tzr_sysmon(void *arg) {
    (void)arg;
#if defined(TZR_ASYNC)
    tzr_async_init();
#endif
    int64_t delay = TZR_SYSMON_MIN;
    int quiet = 0;
    tzr_mutex_lock(&tzr_sysmon_state.lock);
    for (;;) {
        if (atomic_load(&tzr_sched.npidle) == tzr_sched.nprocs) {
            /* A request whose G ended without a check would keep the count up, and every check on
             * its slow path, while sysmon sleeps: nothing runs on an idle P to answer it. */
            for (int i = 0; i < tzr_sched.nprocs; i++) tzr_preempt_clear(tzr_sched.allp[i]);
            /* Dekker with tzr_pidleget: either it sees `parked`, or this sees the P it took. */
            atomic_store(&tzr_sysmon_state.parked, 1);
            while (atomic_load(&tzr_sysmon_state.parked) && atomic_load(&tzr_sched.npidle) == tzr_sched.nprocs)
                tzr_cond_wait_for(&tzr_sysmon_state.wake, &tzr_sysmon_state.lock, -1);
            atomic_store(&tzr_sysmon_state.parked, 0);
            delay = TZR_SYSMON_MIN;
            quiet = 0;
        }
        if (!tzr_sysmon_state.nudged) {
#if defined(_WIN32)
            tzr_sysmon_wait(&tzr_sysmon_state.wake, &tzr_sysmon_state.lock, delay);
#else
            tzr_cond_wait_for(&tzr_sysmon_state.wake, &tzr_sysmon_state.lock, delay);
#endif
        }
#if defined(_WIN32)
        else tzr_hires_clear_wake(&tzr_sysmon_wait_state);
#endif
        tzr_sysmon_state.nudged = 0;
        tzr_mutex_unlock(&tzr_sysmon_state.lock);
        int64_t now = tzr_nanotime();
        int took = tzr_retake(now);
        took |= tzr_preempt_scan(now);
        tzr_mutex_lock(&tzr_sysmon_state.lock);
        if (took) {
            delay = TZR_SYSMON_MIN;
            quiet = 0;
        } else if (++quiet > 50 && delay < TZR_SYSMON_MAX) {
            delay = delay * 2 > TZR_SYSMON_MAX ? TZR_SYSMON_MAX : delay * 2;
        }
    }
    return NULL;
}

static void tzr_sysmon_init(void) {
    tzr_timer_cond_init(&tzr_sysmon_state.wake);
#if defined(_WIN32)
    tzr_sysmon_wait_init();
#endif
    tzr_thread_start(tzr_sysmon, NULL, 256 * 1024, "cannot start the sysmon thread");
    atomic_store(&tzr_sysmon_state.started, 1);
}

static void tzr_sysmon_start(void) {
    if (!atomic_load_explicit(&tzr_sysmon_state.started, memory_order_acquire))
        tzr_run_once(&tzr_sysmon_state.once, tzr_sysmon_init);
}

/* The check that the generated code calls when tsuzuri_tz_preempt_pending is not 0 (TZ10), with the
 * count's address (its declaration says that it writes only through that and to the runtime's own
 * memory, which the module does not declare): a G whose P sysmon asked yields, as Routine.yield does
 * (to the end of the global run queue, D6), unless it is inside a trap boundary, whose frame belongs
 * to its thread (a failure domain's closure; the request is taken back and comes again in 10 ms). A
 * pseudo-G, a G that nobody asked and a G whose M holds no P do nothing. The yield keeps errno (and
 * Windows's last error), which a later call in the generated code may still read for the C call
 * before the check. */
static int tzr_trap_boundary(void);
TZR_API void tsuzuri_tz_preempt_check(_Atomic int32_t *pending) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL || m->p == NULL) return;
    tzr_p *p = m->p;
    if (!atomic_load_explicit(&p->preempt, memory_order_relaxed)
        || !atomic_exchange_explicit(&p->preempt, 0, memory_order_acquire))
        return;
    atomic_fetch_sub_explicit(pending, 1, memory_order_relaxed);
    if (tzr_trap_boundary()) return;
    int saved = tzr_errno_get();
#if defined(_WIN32)
    DWORD last = GetLastError();
#endif
    tsuzuri_tz_yield();
#if defined(_WIN32)
    SetLastError(last);
#endif
    tzr_errno_set(saved);
}

/* The spawn scope of the calling G, and setting it back: a failure domain that a trap left
 * restores the scope that it was entered with (TZ02), since the trap skipped the scope leave of the
 * code between. */
TZR_API void *tsuzuri_tz_scope_current(void) { return tzr_current()->spawn_scope; }
TZR_API void tsuzuri_tz_scope_reset(void *scope) { tzr_current()->spawn_scope = scope; }

/* The message of a failure that the generated code traps for (TZ02, TZ03, TZ06). The numbers are
 * fixed: a new message goes at the end. */
TZR_API void tsuzuri_tz_report(int32_t what) {
    /* GA15: 2D char array avoids pointer relocations (lives in __TEXT,__const on every linker). */
    static const char messages[][100] = {
        "",
        "send on closed Channel",
        "close of closed Channel",
        "negative WaitGroup counter",
        "Mutex.with_lock cannot be nested",
        "a tzroutine cannot yield or wait inside Mutex.with_lock; move the call outside the critical section",
        "RwMutex cannot be locked again by the tzroutine that holds it",
        "Semaphore released more than it acquired",
        "Semaphore weight is negative or larger than its capacity",
    };
    if (what > 0 && what < (int32_t)(sizeof messages / sizeof messages[0])) {
        char buffer[256];
        int length = snprintf(buffer, sizeof buffer, "Tsuzuri runtime: %s\n", messages[what]);
        if (length > 0) {
            size_t count = (size_t)length < sizeof buffer ? (size_t)length : sizeof buffer - 1;
            tzr_report(buffer, count);
        }
    }
}

/* Routine.count: the tzroutines that exist, counting the caller's thread as one (Go counts main). */
TZR_API int64_t tsuzuri_tz_count(void) { return atomic_load(&tzr_sched.ngoroutines) + 1; }

/* Routine.max_procs: the number of Ps (TSUZURI_MAXPROCS, or the online CPUs, at most 256). */
TZR_API int64_t tsuzuri_tz_max_procs(void) {
    tzr_start();
    return tzr_sched.nprocs;
}

/* Routine.cpu_count: the online CPUs, at least 1. */
TZR_API int64_t tsuzuri_tz_cpu_count(void) {
    long cpus = tzr_online_cpus();
    return cpus < 1 ? 1 : cpus;
}
#endif /* !TZR_JSPI */

/* ---------------------------------------------------------------- parking lot (sync) */

/* Address-keyed waiting, like a futex: tzr_addr_wait parks while *addr == expected, tzr_addr_wake
 * wakes up to n waiters of addr. Mutex, RwMutex, WaitGroup, Once, Cond and Semaphore use it. */
#define TZR_BUCKETS 251
typedef struct tzr_waiter {
    tzr_g *g;
    void *addr;
    struct tzr_waiter *next;
} tzr_waiter;
static struct {
    tzr_lock lock;
    tzr_waiter *first, *last;
} tzr_buckets[TZR_BUCKETS];

static size_t tzr_bucket(void *addr) { return ((uintptr_t)addr >> 3) % TZR_BUCKETS; }
static void tzr_unlock_bucket(void *arg) { tzr_lock_release(&tzr_buckets[(size_t)(uintptr_t)arg].lock); }

/* Takes `target` out of bucket b, if it is there (the bucket locked). */
static int tzr_bucket_unlink(size_t b, tzr_waiter *target) {
    tzr_waiter *last = NULL;
    for (tzr_waiter **link = &tzr_buckets[b].first; *link; link = &(*link)->next) {
        if (*link == target) {
            *link = target->next;
            if (*link == NULL) tzr_buckets[b].last = last;
            return 1;
        }
        last = *link;
    }
    return 0;
}

/* Parks while the word at addr, of 64 bits when `wide` and of 32 otherwise (the Mutex's), equals
 * `expected`. Returns 1 for a doomed pseudo-G (deadlock). */
static int tzr_addr_wait(void *addr, uint64_t expected, int wide, const char *reason) {
    size_t b = tzr_bucket(addr);
    tzr_lock_acquire(&tzr_buckets[b].lock);
    uint64_t now = wide ? atomic_load((_Atomic uint64_t *)addr) : atomic_load((_Atomic uint32_t *)addr);
    if (now != expected) {
        tzr_lock_release(&tzr_buckets[b].lock);
        return 0;
    }
    tzr_waiter w = {tzr_current(), (void *)addr, NULL};
    if (tzr_buckets[b].last) tzr_buckets[b].last->next = &w;
    else tzr_buckets[b].first = &w;
    tzr_buckets[b].last = &w;
    if (!tzr_park(tzr_unlock_bucket, (void *)(uintptr_t)b, reason)) return 0;
    /* The detector woke it: cancel the wait, unless a waker took it first (that wake happened with
     * the bucket locked, so it is over, and the wait ended normally). */
    tzr_lock_acquire(&tzr_buckets[b].lock);
    int queued = tzr_bucket_unlink(b, &w);
    tzr_lock_release(&tzr_buckets[b].lock);
    return queued;
}

/* Wakes up to n waiters of addr (all of them when n < 0) with the bucket locked (R3 allows it), so
 * that a waiter that wakes and waits again cannot join the same wake. A waiter is on its own stack,
 * so it is unlinked before it is woken and never read after. */
static int64_t tzr_addr_wake(void *addr, int64_t n) {
    size_t b = tzr_bucket(addr);
    int64_t count = 0;
    tzr_lock_acquire(&tzr_buckets[b].lock);
    tzr_waiter **link = &tzr_buckets[b].first;
    tzr_waiter *last = NULL;
    while (*link && (n < 0 || count < n)) {
        tzr_waiter *w = *link;
        if (w->addr == (void *)addr) {
            *link = w->next;
            count++;
            tzr_ready(w->g);
        } else {
            last = w;
            link = &w->next;
        }
    }
    if (*link == NULL) tzr_buckets[b].last = last;
    tzr_lock_release(&tzr_buckets[b].lock);
    return count;
}

/* ---------------------------------------------------------------- Parallel and Routine.scope (TZ11) */

/* Whether the calling thread is inside a trap boundary (a failure domain, Domain.run, a call of
 * --trap-mode return). The trap frame is the thread's, so no other tzroutine may run an index for
 * it: such a call of Parallel runs every index on the caller, where a trap reaches the frame. */
static int tzr_trap_boundary(void) {
    return tsuzuri_trap_hooks.owner != NULL && tsuzuri_trap_hooks.owner() != NULL;
}

/* One call of Parallel on the scheduler: the caller and its helpers claim the indices one at a
 * time. The job is on the caller's stack: a helper touches it last when it takes itself off
 * `remaining`, and the wake after that uses the address only as a key (a spurious wake of a later
 * waiter of the same address looks again). */
typedef struct tzr_parallel {
    void (*cb)(void *, uint64_t);
    void *ctx;
    uint64_t n;
    _Atomic uint64_t next;      /* the next index to claim */
    _Atomic uint64_t remaining; /* the helpers that have not finished */
} tzr_parallel;

static void tzr_parallel_work(tzr_parallel *job) {
    for (uint64_t i; (i = atomic_fetch_add_explicit(&job->next, 1, memory_order_relaxed)) < job->n;)
        job->cb(job->ctx, i);
}

static void tzr_parallel_helper(void *arg) {
    tzr_parallel *job = arg;
    tzr_parallel_work(job);
    if (atomic_fetch_sub_explicit(&job->remaining, 1, memory_order_acq_rel) == 1) tzr_addr_wake(&job->remaining, 1);
}

/* Parallel.* of a native program (TZ11, every program since TZ12): cb(ctx, i) once for each i < n,
 * on the caller and on min(n, P) - 1 helper tzroutines (min(n, P) when a pseudo-G calls, since it
 * holds no P); returns 0 when every call has returned. Inside a trap boundary the caller runs them
 * all in index order. Only a callback that waits can leave the wait to the deadlock detector, which
 * has reported it: the call has no source position, so it traps here (as the end of a boundary
 * does), and the logic trap stays the callback's. */
TZR_API int32_t tsuzuri_tz_parallel(void (*cb)(void *, uint64_t), void *ctx, uint64_t n) {
    if (n == 0) return 0;
    if (tzr_trap_boundary()) {
        for (uint64_t i = 0; i < n; i++) cb(ctx, i);
        return 0;
    }
    tzr_start();
    tzr_g *g = tzr_current();
    uint64_t procs = (uint64_t)tzr_sched.nprocs;
    uint64_t helpers = (n < procs ? n : procs) - (g->kind == TZR_KIND_ROUTINE ? 1 : 0);
    tzr_parallel job = {cb, ctx, n, 0, helpers};
    tzr_scope *scope = tzr_spawn_scope(g);
    for (uint64_t k = 0; k < helpers; k++) tzr_spawn(scope, tzr_parallel_helper, &job, 0);
    tzr_parallel_work(&job);
    for (uint64_t r; (r = atomic_load_explicit(&job.remaining, memory_order_acquire)) != 0;)
        if (tzr_addr_wait(&job.remaining, r, 1, "Parallel")) TZR_TRAP();
    return 0;
}

/* Parallel.init_with_worker (F22): runs `cb(ctx, worker_id)` once on each of `min(n, P)` workers
 * (the caller with worker_id 0 and `min(n, P) - 1` helper tzroutines with distinct worker_ids in
 * `1 .. min(n, P) - 1`). Inside a trap boundary the caller runs alone with worker_id 0. */
typedef struct tzr_parallel_worker {
    void (*cb)(void *, uint64_t);
    void *ctx;
    _Atomic uint64_t next_worker;
    _Atomic uint64_t remaining;
} tzr_parallel_worker;

static void tzr_parallel_worker_helper(void *arg) {
    tzr_parallel_worker *job = arg;
    uint64_t worker_id = atomic_fetch_add_explicit(&job->next_worker, 1, memory_order_relaxed);
    job->cb(job->ctx, worker_id);
    if (atomic_fetch_sub_explicit(&job->remaining, 1, memory_order_acq_rel) == 1) tzr_addr_wake(&job->remaining, 1);
}

TZR_API int64_t tsuzuri_tz_parallel_worker_limit(void) {
    if (tzr_trap_boundary()) return 1;
    tzr_start();
    return tzr_sched.nprocs;
}

TZR_API int32_t tsuzuri_tz_parallel_worker(void (*cb)(void *, uint64_t), void *ctx, uint64_t n) {
    if (n == 0) return 0;
    if (tzr_trap_boundary()) {
        cb(ctx, 0);
        return 0;
    }
    tzr_start();
    tzr_g *g = tzr_current();
    uint64_t procs = (uint64_t)tzr_sched.nprocs;
    uint64_t workers = n < procs ? n : procs;
    uint64_t helpers = workers - 1;
    if (helpers == 0) {
        cb(ctx, 0);
        return 0;
    }
    tzr_parallel_worker job = {cb, ctx, 1, helpers};
    tzr_scope *scope = tzr_spawn_scope(g);
    for (uint64_t k = 0; k < helpers; k++) tzr_spawn(scope, tzr_parallel_worker_helper, &job, 0);
    cb(ctx, 0);
    for (uint64_t r; (r = atomic_load_explicit(&job.remaining, memory_order_acquire)) != 0;)
        if (tzr_addr_wait(&job.remaining, r, 1, "Parallel")) TZR_TRAP();
    return 0;
}

/* Routine.scope: child i calls cb(ctx, i) on a tzroutine of its own, and the call returns when
 * every child, and every tzroutine that they spawned, has finished. Its scope is no boundary: the
 * timers that the children make belong to the caller's boundary, as the caller's own do. Returns
 * 0, or 2 when the deadlock detector ended the wait. */
typedef struct {
    void (*cb)(void *, uint64_t);
    void *ctx;
    uint64_t index;
} tzr_scope_child;

static void tzr_scope_child_run(void *arg) {
    tzr_scope_child child = *(tzr_scope_child *)arg;
    free(arg);
    child.cb(child.ctx, child.index);
}

TZR_API int32_t tsuzuri_tz_scope_run(void (*cb)(void *, uint64_t), void *ctx, uint64_t n) {
    tzr_start();
    tzr_g *g = tzr_current();
    tzr_scope *scope = calloc(1, sizeof *scope);
    if (scope == NULL) tzr_fatal("out of memory");
    scope->boundary = tzr_spawn_scope(g)->boundary;
    for (uint64_t i = 0; i < n; i++) {
        tzr_scope_child *child = malloc(sizeof *child);
        if (child == NULL) tzr_fatal("out of memory");
        *child = (tzr_scope_child){cb, ctx, i};
        tzr_spawn(scope, tzr_scope_child_run, child, 0);
    }
    if (tzr_scope_wait(scope)) return 2; /* the scope stays: a child may still end and touch it */
    free(scope);
    return 0;
}

/* The parking lot for the sync types that TZ06 writes in C (RwMutex, Once, Cond, Semaphore). */
TZR_API int32_t tsuzuri_tz_addr_wait(_Atomic uint64_t *addr, uint64_t expected) {
    return tzr_addr_wait(addr, expected, 1, "sync wait") ? 2 : 0;
}

TZR_API int64_t tsuzuri_tz_addr_wake(_Atomic uint64_t *addr, int64_t n) {
    (void)tzr_current(); /* a host thread counts as running while it wakes (the detector) */
    return tzr_addr_wake(addr, n < 0 ? -1 : n);
}

/* Mutex: the word is 0 free, 1 held, 2 held with waiters (Drepper's three states). */
TZR_API int32_t tsuzuri_tz_mutex_lock(_Atomic uint64_t *word) {
    (void)tzr_current(); /* a host thread that holds the lock counts as running (the detector) */
    uint64_t c = 0;
    if (atomic_compare_exchange_strong_explicit(word, &c, 1, memory_order_acquire, memory_order_relaxed)) return 0;
    for (int spin = 0; spin < 32; spin++) {
        c = 0;
        if (atomic_load_explicit(word, memory_order_relaxed) == 0
            && atomic_compare_exchange_weak_explicit(word, &c, 1, memory_order_acquire, memory_order_relaxed)) return 0;
    }
    while (atomic_exchange_explicit(word, 2, memory_order_acquire) != 0)
        if (tzr_addr_wait(word, 2, 1, "Mutex lock")) return 2;
    return 0;
}

TZR_API void tsuzuri_tz_mutex_unlock(_Atomic uint64_t *word) {
    (void)tzr_current();
    if (atomic_exchange_explicit(word, 0, memory_order_release) == 2) tzr_addr_wake(word, 1);
}

/* WaitGroup: the word is the counter. */
TZR_API int32_t tsuzuri_tz_waitgroup_add(_Atomic uint64_t *word, int64_t delta) {
    (void)tzr_current();
    /* Unsigned arithmetic: a counter outside [0, INT64_MAX] is an error, not an overflow. */
    uint64_t v = atomic_fetch_add(word, (uint64_t)delta) + (uint64_t)delta;
    if (v > (uint64_t)INT64_MAX) return 1; /* the generated code traps: negative WaitGroup counter */
    if (v == 0) tzr_addr_wake(word, -1);
    return 0;
}

TZR_API int32_t tsuzuri_tz_waitgroup_wait(_Atomic uint64_t *word) {
    (void)tzr_current();
    for (;;) {
        uint64_t v = atomic_load(word);
        if (v == 0) return 0;
        if (tzr_addr_wait(word, v, 1, "WaitGroup.wait")) return 2;
    }
}

/* ---------------------------------------------------------------- DataChannel (TZ12) */

/* DataChannel (F10 Phase 2, renamed in TZ03) on the scheduler: the generated code allocates and
 * initializes the block (src/llvm_sync.rs) and calls these with the ABI and statuses that the task
 * pool (task.c, removed in TZ12) had: 0 done, 1 no receiver or no sender is left, 2 deadlock. The
 * header of the block is ten words;
 * the reserved word (offset 56) is the channel's tzr_lock and the two waiter words (64 and 72) are
 * the heads of the receivers' and the senders' queues, all zero from the generated code. A G or a
 * pseudo-G that cannot go on waits in its queue and tries again when it is woken: the one that adds
 * an item wakes one receiver, the one that takes one wakes one sender, and the last sender (receiver)
 * wakes every receiver (sender). The ring of items follows the header. */
typedef struct tzr_dwaiter {
    tzr_g *g;
    struct tzr_dwaiter *next;
} tzr_dwaiter;

struct tzr_dchan {
    uint64_t capacity;
    uint64_t item_size;
    uint64_t head;
    uint64_t count;
    uint64_t senders;
    uint64_t receivers;
    uint64_t owners;
    tzr_lock lock;
    tzr_dwaiter *waiters[2]; /* 0 receivers, 1 senders */
#if defined(TZR_JSPI)
    uint32_t reserved[2]; /* the two waiter words are 8 bytes each in the block: wasm32 has 4-byte pointers */
#endif
};
_Static_assert(sizeof(struct tzr_dchan) == 80, "DataChannel block layout");
_Static_assert(sizeof(tzr_lock) == 8, "DataChannel lock word");

static unsigned char *tzr_dchan_slot(struct tzr_dchan *c, uint64_t offset) {
    uint64_t stride = c->item_size ? c->item_size : 1;
    return (unsigned char *)c + sizeof *c + ((c->head + offset) % c->capacity) * stride;
}

static void tzr_unlock_dchan(void *arg) { tzr_lock_release(&((struct tzr_dchan *)arg)->lock); }

/* Wakes the first waiter of `side`, or all of them (the channel's lock held, and released). */
static void tzr_dchan_wake(struct tzr_dchan *c, int side, int all) {
    tzr_dwaiter *first = c->waiters[side];
    if (first == NULL) {
        tzr_lock_release(&c->lock);
        return;
    }
    if (!all) {
        c->waiters[side] = first->next;
        tzr_ready_unlock(first->g, &c->lock);
        return;
    }
    c->waiters[side] = NULL;
    /* a waiter's record is on its stack: each is unlinked before it is woken, with the lock held so
     * that a pseudo-G woken by the detector meanwhile waits for the lock before it looks */
    while (first != NULL) {
        tzr_dwaiter *next = first->next;
        tzr_ready(first->g);
        first = next;
    }
    tzr_lock_release(&c->lock);
}

/* Waits in the queue of `side` until woken (the channel's lock held, and released). Returns 1 when the
 * deadlock detector ended the wait, with the record taken out of the queue. */
static int tzr_dchan_wait(struct tzr_dchan *c, int side, const char *reason) {
    tzr_dwaiter w = {tzr_current(), NULL};
    tzr_dwaiter **link = &c->waiters[side];
    while (*link) link = &(*link)->next;
    *link = &w;
    if (!tzr_park(tzr_unlock_dchan, c, reason)) return 0;
    tzr_lock_acquire(&c->lock);
    for (link = &c->waiters[side]; *link; link = &(*link)->next) {
        if (*link == &w) {
            *link = w.next;
            tzr_lock_release(&c->lock);
            return 1;
        }
    }
    tzr_lock_release(&c->lock);
    return 0; /* a waker took it first: the wait ended normally */
}

TZR_API int32_t tsuzuri_channel_send(void *block, const void *item) {
    struct tzr_dchan *c = block;
    (void)tzr_current(); /* a thread counts as running while it sends (the detector) */
    for (;;) {
        tzr_lock_acquire(&c->lock);
        if (c->receivers == 0) {
            tzr_lock_release(&c->lock);
            return 1;
        }
        if (c->count < c->capacity) {
            /* a unit item has no bytes, and its pointer may be NULL (memcpy's are nonnull) */
            if (c->item_size != 0) memcpy(tzr_dchan_slot(c, c->count), item, c->item_size);
            c->count++;
            tzr_dchan_wake(c, 0, 0);
            return 0;
        }
        if (tzr_dchan_wait(c, 1, "DataChannel.send")) return 2;
    }
}

TZR_API int32_t tsuzuri_channel_recv(void *block, void *item) {
    struct tzr_dchan *c = block;
    (void)tzr_current();
    for (;;) {
        tzr_lock_acquire(&c->lock);
        if (c->count > 0) {
            if (c->item_size != 0) memcpy(item, tzr_dchan_slot(c, 0), c->item_size);
            c->head = (c->head + 1) % c->capacity;
            c->count--;
            tzr_dchan_wake(c, 1, 0);
            return 0;
        }
        if (c->senders == 0) {
            tzr_lock_release(&c->lock);
            return 1;
        }
        if (tzr_dchan_wait(c, 0, "DataChannel.recv")) return 2;
    }
}

TZR_API void tsuzuri_channel_clone_sender(void *block) {
    struct tzr_dchan *c = block;
    tzr_lock_acquire(&c->lock);
    c->senders++;
    c->owners++;
    tzr_lock_release(&c->lock);
}

/* Releases a sender (kind 0) or a receiver (kind 1): the last sender wakes the receivers that wait
 * for an item, the last receiver the senders that wait for room. The result is 1 for the owner of
 * the last handle, which drops what is left and frees the block. */
TZR_API int32_t tsuzuri_channel_close(void *block, int32_t kind) {
    struct tzr_dchan *c = block;
    tzr_lock_acquire(&c->lock);
    int32_t last = --c->owners == 0;
    if (kind == 0 ? --c->senders == 0 : --c->receivers == 0) tzr_dchan_wake(c, kind == 0 ? 0 : 1, 1);
    else tzr_lock_release(&c->lock);
    return last;
}

/* ---------------------------------------------------------------- sync (TZ06) */

/* The locks that a G holds (Mutex, and the read and write locks of RwMutex), in the order taken, so
 * that taking one again traps instead of waiting for itself (D4), and a failure domain that a trap
 * left releases what was taken inside it (tsuzuri_tz_held_restore). The list is the G's own, out of
 * the frames: a trap leaves the frames of the critical sections behind. The low bits of an entry
 * are its kind (the words are 8-byte aligned in their cells). */
enum { TZR_HELD_MUTEX = 0, TZR_HELD_READ = 1, TZR_HELD_WRITE = 2 };
#define TZR_HELD_KIND 3u

static int tzr_held_has(tzr_g *g, const void *word) {
    for (uint32_t i = 0; i < g->held_count; i++)
        if ((g->held[i] & ~(uintptr_t)TZR_HELD_KIND) == (uintptr_t)word) return 1;
    return 0;
}

static void tzr_held_push(tzr_g *g, const void *word, unsigned kind) {
    if (g->held_count == g->held_capacity) {
        uint32_t capacity = g->held_capacity ? g->held_capacity * 2 : 8;
        uintptr_t *held = realloc(g->held, capacity * sizeof *held);
        if (held == NULL) tzr_fatal("out of memory");
        g->held = held;
        g->held_capacity = capacity;
    }
    g->held[g->held_count++] = (uintptr_t)word | kind;
}

/* Takes the last entry of `word` off the list (a critical section ends where it began). */
static void tzr_held_pop(tzr_g *g, const void *word) {
    for (uint32_t i = g->held_count; i-- > 0;) {
        if ((g->held[i] & ~(uintptr_t)TZR_HELD_KIND) == (uintptr_t)word) {
            memmove(&g->held[i], &g->held[i + 1], (g->held_count - i - 1) * sizeof *g->held);
            g->held_count--;
            return;
        }
    }
}

/* Mutex.with_lock of a program that uses the tzroutine runtime (TZ06): the 32-bit word of the cell
 * is 0 free, 1 held, 2 held with waiters. Only the G waits: the lock is the G's, so a holder may
 * wait for a channel, a select or another lock (Go's sync.Mutex). Returns 1 when the G holds this
 * mutex already (the generated code reports 4 and traps), 2 on a deadlock. */
TZR_API int32_t tsuzuri_tz_mutex32_lock(_Atomic uint32_t *word) {
    tzr_g *g = tzr_current();
    if (tzr_held_has(g, word)) return 1;
    uint32_t c = 0;
    if (!atomic_compare_exchange_strong_explicit(word, &c, 1, memory_order_acquire, memory_order_relaxed)) {
        int taken = 0;
        for (int spin = 0; spin < 32 && !taken; spin++) {
            c = 0;
            taken = atomic_load_explicit(word, memory_order_relaxed) == 0
                    && atomic_compare_exchange_weak_explicit(word, &c, 1, memory_order_acquire, memory_order_relaxed);
        }
        if (!taken)
            while (atomic_exchange_explicit(word, 2, memory_order_acquire) != 0)
                if (tzr_addr_wait(word, 2, 0, "Mutex lock")) return 2;
    }
    tzr_held_push(g, word, TZR_HELD_MUTEX);
    return 0;
}

TZR_API void tsuzuri_tz_mutex32_unlock(_Atomic uint32_t *word) {
    tzr_held_pop(tzr_current(), word);
    if (atomic_exchange_explicit(word, 0, memory_order_release) == 2) tzr_addr_wake(word, 1);
}

/* RwMutex (TZ06): the low 32 bits of the word count the readers, bits 32 to 62 the writers that wait
 * and bit 63 says that a writer holds it. While a writer waits, new readers stay out, so readers
 * cannot starve the writers (Go's policy): a waiting writer counts itself once and takes itself off
 * the count when it takes the lock, and a release keeps the count. Every change that can let a
 * waiter in wakes them all: the last reader when writers wait, and the writer's release; a woken
 * waiter looks again. 1 means the G holds this lock already in some mode (reported 6), 2 a
 * deadlock. */
#define TZR_RW_WRITER (UINT64_C(1) << 63)
#define TZR_RW_WAITER (UINT64_C(1) << 32)
#define TZR_RW_WAITERS (TZR_RW_WRITER - TZR_RW_WAITER)
#define TZR_RW_READERS (TZR_RW_WAITER - 1)

TZR_API int32_t tsuzuri_tz_rw_read_lock(_Atomic uint64_t *word) {
    tzr_g *g = tzr_current();
    if (tzr_held_has(g, word)) return 1;
    for (;;) {
        uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
        if ((s & (TZR_RW_WRITER | TZR_RW_WAITERS)) == 0) {
            if (atomic_compare_exchange_weak_explicit(word, &s, s + 1, memory_order_acquire, memory_order_relaxed)) break;
            continue;
        }
        if (tzr_addr_wait(word, s, 1, "RwMutex.with_read")) return 2;
    }
    tzr_held_push(g, word, TZR_HELD_READ);
    return 0;
}

TZR_API void tsuzuri_tz_rw_read_unlock(_Atomic uint64_t *word) {
    tzr_held_pop(tzr_current(), word);
    uint64_t s = atomic_fetch_sub_explicit(word, 1, memory_order_release) - 1;
    if ((s & TZR_RW_READERS) == 0 && (s & TZR_RW_WAITERS)) tzr_addr_wake(word, -1);
}

TZR_API int32_t tsuzuri_tz_rw_write_lock(_Atomic uint64_t *word) {
    tzr_g *g = tzr_current();
    if (tzr_held_has(g, word)) return 1;
    int counted = 0;
    for (;;) {
        uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
        if ((s & (TZR_RW_WRITER | TZR_RW_READERS)) == 0) {
            uint64_t taken = (s | TZR_RW_WRITER) - (counted ? TZR_RW_WAITER : 0);
            if (atomic_compare_exchange_weak_explicit(word, &s, taken, memory_order_acquire, memory_order_relaxed)) break;
            continue;
        }
        if (!counted) {
            if (!atomic_compare_exchange_weak_explicit(word, &s, s + TZR_RW_WAITER, memory_order_relaxed,
                                                       memory_order_relaxed)) continue;
            s += TZR_RW_WAITER;
            counted = 1;
        }
        if (tzr_addr_wait(word, s, 1, "RwMutex.with_write")) {
            atomic_fetch_sub_explicit(word, TZR_RW_WAITER, memory_order_relaxed);
            return 2;
        }
    }
    tzr_held_push(g, word, TZR_HELD_WRITE);
    return 0;
}

TZR_API void tsuzuri_tz_rw_write_unlock(_Atomic uint64_t *word) {
    tzr_held_pop(tzr_current(), word);
    atomic_fetch_and_explicit(word, ~TZR_RW_WRITER, memory_order_release);
    tzr_addr_wake(word, -1);
}

/* The depth of the calling G's held locks, and the release of those that a trap left above it: a
 * failure domain and a pool item restore the depth that they began with (TZ06, as the mark of the
 * thread-owned Mutex of TZ02 was). */
TZR_API int32_t tsuzuri_tz_held_depth(void) { return (int32_t)tzr_current()->held_count; }

TZR_API void tsuzuri_tz_held_restore(int32_t depth) {
    tzr_g *g = tzr_current();
    while (g->held_count > (uint32_t)depth) {
        uintptr_t entry = g->held[g->held_count - 1];
        void *word = (void *)(entry & ~(uintptr_t)TZR_HELD_KIND);
        switch (entry & TZR_HELD_KIND) {
        case TZR_HELD_MUTEX: tsuzuri_tz_mutex32_unlock(word); break;
        case TZR_HELD_READ: tsuzuri_tz_rw_read_unlock(word); break;
        default: tsuzuri_tz_rw_write_unlock(word); break;
        }
    }
}

#if !defined(TZR_JSPI)
/* moved below tzr_timers so tzr_abandon can inspect scope->timers without changing lock order (GB36) */
#endif

/* Once and OnceValue (TZ06): the word is 0 not run, 1 running, 2 done. begin returns 1 to the caller
 * that runs the function, 0 once it is done (after waiting for the one that runs it), 2 on a
 * deadlock (a function that calls its own Once waits for itself, D6). end publishes the value. */
TZR_API int32_t tsuzuri_tz_once_begin(_Atomic uint64_t *word) {
    (void)tzr_current();
    for (;;) {
        uint64_t s = atomic_load_explicit(word, memory_order_acquire);
        if (s == 2) return 0;
        if (s == 0) {
            if (atomic_compare_exchange_weak_explicit(word, &s, 1, memory_order_acquire, memory_order_acquire)) return 1;
            continue;
        }
        if (tzr_addr_wait(word, 1, 1, "Once.call")) return 2;
    }
}

TZR_API void tsuzuri_tz_once_end(_Atomic uint64_t *word) {
    (void)tzr_current();
    atomic_store_explicit(word, 2, memory_order_release);
    tzr_addr_wake(word, -1);
}

/* Cond.wait_with (TZ06 Phase 2): with the mutex held and the predicate false, `observed` is the
 * sequence number read under the lock. Releases the mutex, waits while the number is unchanged and
 * takes the mutex again. A signal adds one to the number, so a wake between the release and the
 * wait is not lost; a spurious one is harmless (the caller checks the predicate again). */
TZR_API int32_t tsuzuri_tz_cond_wait(_Atomic uint64_t *sequence, _Atomic uint32_t *mutex, uint64_t observed) {
    tsuzuri_tz_mutex32_unlock(mutex);
    int doomed = tzr_addr_wait(sequence, observed, 1, "Cond.wait_with");
    int32_t status = tsuzuri_tz_mutex32_lock(mutex);
    return doomed ? 2 : status;
}

TZR_API void tsuzuri_tz_cond_wake(_Atomic uint64_t *sequence, int64_t n) {
    (void)tzr_current();
    atomic_fetch_add_explicit(sequence, 1, memory_order_release);
    tzr_addr_wake(sequence, n);
}

/* Semaphore (x/sync/semaphore.Weighted, TZ06 Phase 2): the word is the free weight. The generated
 * code checks the weight against the capacity first. A release wakes every waiter, which take
 * what they can in no particular order (D7). */
TZR_API int32_t tsuzuri_tz_sem_acquire(_Atomic uint64_t *word, uint64_t weight, int32_t block) {
    (void)tzr_current();
    for (;;) {
        uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
        if (s >= weight) {
            if (atomic_compare_exchange_weak_explicit(word, &s, s - weight, memory_order_acquire, memory_order_relaxed)) return 0;
            continue;
        }
        if (!block) return 1;
        if (tzr_addr_wait(word, s, 1, "Semaphore.acquire")) return 2;
    }
}

/* Returns 1 when the free weight would pass the capacity (reported 7). */
TZR_API int32_t tsuzuri_tz_sem_release(_Atomic uint64_t *word, uint64_t weight, uint64_t capacity) {
    (void)tzr_current();
    uint64_t s = atomic_load_explicit(word, memory_order_relaxed);
    do {
        if (weight > capacity - s) return 1;
    } while (!atomic_compare_exchange_weak_explicit(word, &s, s + weight, memory_order_release, memory_order_relaxed));
    tzr_addr_wake(word, -1);
    return 0;
}

#endif /* TZR_SINGLE */

/* ---------------------------------------------------------------- channels */

struct tzr_sudog {
    tzr_g *g;
    tzr_sudog *next, *prev;
    void *elem;
    tzr_chan *c;
    int is_select;
    int success;
};

typedef struct {
    tzr_sudog *first, *last;
} tzr_waitq;

/* The block that Channel.make allocates: this header, then capacity * elem_size bytes. */
struct tzr_chan {
    tzr_lock lock;
    _Atomic uint64_t refs;
    uint64_t elem_size;
    uint64_t capacity;
    uint64_t count;
    uint64_t sendx;
    uint64_t recvx;
    uint64_t closed;
    tzr_waitq recvq;
    tzr_waitq sendq;
    uint64_t reserved[4 + (8 - sizeof(void *)) / 2]; /* the queues are half as large on wasm32 */
};
_Static_assert(sizeof(struct tzr_chan) == 128, "channel header is 128 bytes");
#define TZR_CHAN_BUF(c, i) ((char *)(c) + sizeof(struct tzr_chan) + (i) * (c)->elem_size)

enum { TZR_OK = 0, TZR_CLOSED = 1, TZR_DEADLOCK = 2, TZR_WOULD_BLOCK = 3 };

static void tzr_enqueue(tzr_waitq *q, tzr_sudog *s) {
    s->next = NULL;
    s->prev = q->last;
    if (q->last) q->last->next = s;
    else q->first = s;
    q->last = s;
}

static void tzr_unlink(tzr_waitq *q, tzr_sudog *s) {
    if (s->prev) s->prev->next = s->next;
    else if (q->first == s) q->first = s->next;
    else return; /* not queued */
    if (s->next) s->next->prev = s->prev;
    else q->last = s->prev;
    s->next = s->prev = NULL;
}

/* Takes the first waiter that is not a select that another case already won. */
static tzr_sudog *tzr_dequeue(tzr_waitq *q) {
    for (;;) {
        tzr_sudog *s = q->first;
        if (s == NULL) return NULL;
        q->first = s->next;
        if (q->first) q->first->prev = NULL;
        else q->last = NULL;
        s->next = s->prev = NULL;
        if (s->is_select) {
            uint32_t expected = 0;
            if (!atomic_compare_exchange_strong(&s->g->select_done, &expected, 1)) continue;
        }
        return s;
    }
}

TZR_API void tsuzuri_tz_chan_init(tzr_chan *c, int64_t elem_size, int64_t capacity) {
    memset(c, 0, sizeof *c);
    atomic_store(&c->refs, 1);
    c->elem_size = (uint64_t)elem_size;
    c->capacity = (uint64_t)capacity;
}

TZR_API void tsuzuri_tz_chan_share(tzr_chan *c) { atomic_fetch_add_explicit(&c->refs, 1, memory_order_relaxed); }

/* Returns 1 when this was the last handle: the generated code then takes the buffered items with
 * tsuzuri_tz_chan_drain, drops them and frees the block. */
TZR_API int32_t tsuzuri_tz_chan_release(tzr_chan *c) {
    return atomic_fetch_sub_explicit(&c->refs, 1, memory_order_acq_rel) == 1;
}

TZR_API int32_t tsuzuri_tz_chan_drain(tzr_chan *c, void *out) {
    if (c->count == 0) return 0;
    memcpy(out, TZR_CHAN_BUF(c, c->recvx), c->elem_size);
    c->recvx = (c->recvx + 1) % c->capacity;
    c->count--;
    return 1;
}

static void tzr_unlock_chan(void *arg) { tzr_lock_release(&((tzr_chan *)arg)->lock); }

static void tzr_send_to(tzr_chan *c, tzr_sudog *s, const void *elem) {
    /* c->lock held; s is a receiver */
    if (s->elem) memcpy(s->elem, elem, c->elem_size);
    s->success = 1;
    s->g->param = s;
}

static void tzr_recv_from(tzr_chan *c, tzr_sudog *s, void *out) {
    /* c->lock held; s is a sender and the buffer, if any, is full */
    if (c->capacity == 0) {
        memcpy(out, s->elem, c->elem_size);
    } else {
        memcpy(out, TZR_CHAN_BUF(c, c->recvx), c->elem_size);
        memcpy(TZR_CHAN_BUF(c, c->recvx), s->elem, c->elem_size);
        c->recvx = (c->recvx + 1) % c->capacity;
        c->sendx = c->recvx;
    }
    s->success = 1;
    s->g->param = s;
}

/* After the detector woke a waiting pseudo-G: takes its sudog out of q and returns 1, or returns 0
 * when a waker took it first (that wake happened with the channel locked: the operation is done). */
static int tzr_cancel(tzr_chan *c, tzr_waitq *q, tzr_sudog *s) {
    tzr_lock_acquire(&c->lock);
    int queued = s->prev != NULL || q->first == s;
    if (queued) tzr_unlink(q, s);
    tzr_lock_release(&c->lock);
    return queued;
}

/* block = 0 is try_send. Returns TZR_OK, TZR_CLOSED (the generated code traps for send),
 * TZR_WOULD_BLOCK (try only) or TZR_DEADLOCK. */
static int32_t tzr_chan_send(tzr_chan *c, const void *elem, int32_t block) {
    tzr_lock_acquire(&c->lock);
    if (c->closed) {
        tzr_lock_release(&c->lock);
        return TZR_CLOSED;
    }
    tzr_sudog *s = tzr_dequeue(&c->recvq);
    if (s) {
        tzr_send_to(c, s, elem);
        tzr_ready_unlock(s->g, &c->lock);
        return TZR_OK;
    }
    if (c->count < c->capacity) {
        memcpy(TZR_CHAN_BUF(c, c->sendx), elem, c->elem_size);
        c->sendx = (c->sendx + 1) % c->capacity;
        c->count++;
        tzr_lock_release(&c->lock);
        return TZR_OK;
    }
    if (!block) {
        tzr_lock_release(&c->lock);
        return TZR_WOULD_BLOCK;
    }
    tzr_sudog me = {.g = tzr_current(), .elem = (void *)elem, .c = c};
    me.g->param = NULL;
    tzr_enqueue(&c->sendq, &me);
    if (tzr_park(tzr_unlock_chan, c, "Channel.send") && tzr_cancel(c, &c->sendq, &me)) return TZR_DEADLOCK;
    return me.success ? TZR_OK : TZR_CLOSED;
}

TZR_API int32_t tsuzuri_tz_chan_send(tzr_chan *c, const void *elem, int32_t block) {
    (void)tzr_current(); /* a host thread counts as running while it hands over (the detector) */
    return tzr_chan_send(c, elem, block);
}

/* Returns TZR_OK (out holds the item), TZR_CLOSED (closed and empty), TZR_WOULD_BLOCK or TZR_DEADLOCK. */
TZR_API int32_t tsuzuri_tz_chan_recv(tzr_chan *c, void *out, int32_t block) {
    (void)tzr_current();
    tzr_lock_acquire(&c->lock);
    tzr_sudog *s = tzr_dequeue(&c->sendq);
    if (s) {
        tzr_recv_from(c, s, out);
        tzr_ready_unlock(s->g, &c->lock);
        return TZR_OK;
    }
    if (c->count > 0) {
        memcpy(out, TZR_CHAN_BUF(c, c->recvx), c->elem_size);
        c->recvx = (c->recvx + 1) % c->capacity;
        c->count--;
        tzr_lock_release(&c->lock);
        return TZR_OK;
    }
    if (c->closed) {
        tzr_lock_release(&c->lock);
        return TZR_CLOSED;
    }
    if (!block) {
        tzr_lock_release(&c->lock);
        return TZR_WOULD_BLOCK;
    }
    tzr_sudog me = {.g = tzr_current(), .elem = out, .c = c};
    me.g->param = NULL;
    tzr_enqueue(&c->recvq, &me);
    if (tzr_park(tzr_unlock_chan, c, "Channel.recv") && tzr_cancel(c, &c->recvq, &me)) return TZR_DEADLOCK;
    return me.success ? TZR_OK : TZR_CLOSED;
}

/* Returns TZR_OK, or TZR_CLOSED when it was closed already (the generated code traps). */
static int32_t tzr_chan_close(tzr_chan *c) {
    tzr_lock_acquire(&c->lock);
    if (c->closed) {
        tzr_lock_release(&c->lock);
        return TZR_CLOSED;
    }
    c->closed = 1;
    /* Every waiter wakes with the lock held (R3 allows it; see tzr_ready_unlock). A sudog is on its
     * waiter's stack, so it is not read after the wake. */
    for (;;) {
        tzr_sudog *s = tzr_dequeue(&c->recvq);
        if (s == NULL) s = tzr_dequeue(&c->sendq);
        if (s == NULL) break;
        s->success = 0;
        s->g->param = s;
        tzr_ready(s->g);
    }
    tzr_lock_release(&c->lock);
    return TZR_OK;
}

TZR_API int32_t tsuzuri_tz_chan_close(tzr_chan *c) {
    (void)tzr_current();
    return tzr_chan_close(c);
}

TZR_API int64_t tsuzuri_tz_chan_capacity(tzr_chan *c) { return (int64_t)c->capacity; }

TZR_API int64_t tsuzuri_tz_chan_length(tzr_chan *c) {
    tzr_lock_acquire(&c->lock);
    int64_t n = (int64_t)c->count;
    tzr_lock_release(&c->lock);
    return n;
}

#if !defined(TZR_SINGLE)
/* ---------------------------------------------------------------- timers */

/* A timer wakes a sleeper (WAKE, Time.sleep), sends the time to a channel once (SEND, Time.after and
 * Timer) or every period (TICK, Time.tick and Ticker), or starts a function on a new tzroutine
 * (FUNC, Time.after_func) (TZ05). A WAKE timer is on its sleeper's stack. The others are malloc'd
 * (TZ01 D9): Time.after's and Time.tick's belong to the runtime until they fire or stop; a Timer or
 * Ticker handle owns its record (`handle`), which the handle's drop frees. A pending timer other
 * than WAKE is listed in the boundary scope of the G that made it, whose end stops it. */
enum { TZR_TIMER_WAKE, TZR_TIMER_SEND, TZR_TIMER_TICK, TZR_TIMER_FUNC, TZR_TIMER_CTX, TZR_TIMER_NET };
/* DORMANT (TZ07): listed in its boundary but out of the heap and not counted in ntimers, until a
 * context's cancel starts it (Context.after_func): it never fires by the clock, so it does not keep
 * the deadlock detector from looking. */
enum { TZR_TIMER_PENDING, TZR_TIMER_FIRED, TZR_TIMER_STOPPED, TZR_TIMER_DORMANT };

struct tzr_timer {
    int64_t when;               /* the deadline, on tzr_nanotime's clock */
    int64_t period;             /* TICK */
    int kind;
    int state;                  /* tzr_timers.lock, as every field below that changes */
    int handle;                 /* a Timer or Ticker handle owns the record */
    size_t index;               /* its place in the heap while PENDING */
    tzr_g *g;                   /* WAKE: the sleeper */
    tzr_chan *chan;             /* SEND, TICK, and FUNC's closed one: the record holds one reference */
    void (*release)(void *);    /* frees the channel's block: the generated code's deallocator */
    void (*run)(void *);        /* FUNC: calls the boxed function once and frees the box */
    void (*drop)(void *);       /* FUNC: drops the boxed function without calling it */
    void *box;                  /* FUNC: the boxed function, until it runs or is dropped */
    void *ctx;                  /* CTX (TZ07): the context whose deadline this is; the timer is
                                 * part of it and holds one reference while it pends */
    tzr_netwait *net;           /* NET (TZ08): the socket wait whose deadline this is, which holds
                                 * the timer on its G's stack like WAKE */
    tzr_scope *scope;           /* the boundary that lists it, or NULL */
    tzr_timer *scope_next, *scope_prev;
};

/* One heap of timers under a tzr_lock, and one thread that sleeps until the earliest one. The
 * thread sleeps on its own mutex and condition variable (`kicked` prevents a lost wakeup), so the
 * heap lock is a tzr_lock that tzr_park can release (R4). The thread never asks for a G of its own:
 * it sends, readies and spawns through functions that do not call tzr_current. */
static struct {
    tzr_lock lock;
    tzr_timer **heap;
    size_t count, capacity;
    int started;
    tzr_mutex wake_mutex;
    tzr_cond wake;
    int kicked;
} tzr_timers = {
    .wake_mutex = TZR_MUTEX_INIT,
#if !defined(__linux__)
    .wake = TZR_COND_INIT, /* Linux initializes it with the monotonic clock (tzr_timer_cond_init) */
#endif
};

#if !defined(TZR_JSPI)
/* Records the calling thread's scheduler state on entry to a --trap-mode return boundary without
 * calling tzr_current(), so an outside host thread is not counted as running (GB36). */
static void tzr_boundary_enter(tsuzuri_boundary_state *state) {
    tzr_m *m = tzr_this_m();
    tzr_g *g = (m != NULL && m->curg != NULL) ? m->curg : tzr_tls_pseudo;
    if (g == NULL) {
        state->spawn_scope = NULL;
        state->held_count = 0;
        state->locks = 0;
        state->syscall_depth = 0;
        state->host_depth = 0;
        state->outside = 1;
        return;
    }
    state->spawn_scope = g->spawn_scope;
    state->held_count = g->held_count;
    state->locks = g->locks;
    state->syscall_depth = (m != NULL && m->curg != NULL) ? m->syscall_depth : 0;
    state->host_depth = g->host_depth;
    state->outside = g->outside;
}

/* Restores the calling thread's scheduler state saved by tzr_boundary_enter after a trap caught by
 * a --trap-mode return boundary (GB36). Locks are released before decrementing npseudo_running so
 * tzr_checkdead does not mistake a waiter about to wake for a deadlock. */
static void tzr_abandon(const tsuzuri_boundary_state *state) {
    tzr_m *m = tzr_this_m();
    int is_worker = m != NULL && m->curg != NULL;
    if (is_worker && m->syscall_depth > 0) {
        m->syscall_depth = 0;
        tzr_exitsyscall(m);
    }
    tzr_g *g = is_worker ? m->curg : tzr_tls_pseudo;
    if (g == NULL) return;
    tsuzuri_tz_held_restore((int32_t)state->held_count);
    tzr_scope *target = (tzr_scope *)state->spawn_scope;
    while (g->spawn_scope != target && g->spawn_scope != NULL) {
        tzr_scope *scope = g->spawn_scope;
        g->spawn_scope = scope->outer;
        tzr_lock_acquire(&scope->lock);
        int64_t live = scope->live;
        tzr_lock_release(&scope->lock);
        tzr_lock_acquire(&tzr_timers.lock);
        int has_timers = scope->timers != NULL;
        tzr_lock_release(&tzr_timers.lock);
        if (live == 0 && !has_timers) free(scope);
    }
    if (is_worker) {
        while (g->locks > state->locks) tzr_unlockm(g);
        if (state->syscall_depth > 0) {
            tzr_entersyscall(m);
            m->syscall_depth = state->syscall_depth;
        }
    } else if (g->kind == TZR_KIND_THREAD) {
        g->host_depth = state->host_depth;
        if (state->outside && !g->outside) {
            tzr_mutex_lock(&tzr_sched.lock);
            g->outside = 1;
            tzr_sched.npseudo_running--;
            tzr_checkdead();
            tzr_mutex_unlock(&tzr_sched.lock);
        }
    }
}
#endif

#if defined(TZR_JSPI)
/* WebAssembly has no timer thread (TZ09): the glue sets a setTimeout to the earliest deadline that
 * the runtime tells it, which calls tsuzuri_tz_fire. The deadline that it was told last, -1 for none. */
static int64_t tzr_jspi_deadline = -1;
TZR_JSPI_IMPORT("timer") void tzr_jspi_timer(int64_t deadline);

static void tzr_jspi_timer_set(int64_t deadline) {
    if (deadline == tzr_jspi_deadline) return;
    tzr_jspi_deadline = deadline;
    tzr_jspi_timer(deadline);
}

/* The last timer is gone (tzr_timers_gone): the glue's deadlock detector may look again. */
static void tzr_jspi_timers_report(void) { tzr_jspi_timer_set(tzr_timers.count > 0 ? tzr_timers.heap[0]->when : -1); }
static void tzr_jspi_fire_timers(void);
#endif

static void tzr_heap_set(size_t i, tzr_timer *t) {
    tzr_timers.heap[i] = t;
    t->index = i;
}

static void tzr_heap_up(size_t i) {
    while (i > 0) {
        size_t parent = (i - 1) / 2;
        if (tzr_timers.heap[parent]->when <= tzr_timers.heap[i]->when) break;
        tzr_timer *t = tzr_timers.heap[parent];
        tzr_heap_set(parent, tzr_timers.heap[i]);
        tzr_heap_set(i, t);
        i = parent;
    }
}

static void tzr_heap_down(size_t i) {
    for (;;) {
        size_t l = 2 * i + 1, r = l + 1, m = i;
        if (l < tzr_timers.count && tzr_timers.heap[l]->when < tzr_timers.heap[m]->when) m = l;
        if (r < tzr_timers.count && tzr_timers.heap[r]->when < tzr_timers.heap[m]->when) m = r;
        if (m == i) return;
        tzr_timer *t = tzr_timers.heap[m];
        tzr_heap_set(m, tzr_timers.heap[i]);
        tzr_heap_set(i, t);
        i = m;
    }
}

#if !defined(TZR_JSPI)
static void *tzr_timerproc(void *arg);
static _Atomic int tzr_timers_started;
#if defined(_WIN32)
static tzr_hires tzr_timer_wait;
#endif

#if !defined(_WIN32) || defined(TZ_NET_WINSOCK) || defined(TZR_TEST_INTROSPECTION)
/* PR26/PR21: 4-ary min-heap primitives for per-P socket wait deadlines. */
static void tzr_pheap_up(tzr_ptimer_entry *heap, size_t i) {
    tzr_ptimer_entry elem = heap[i];
    while (i > 0) {
        size_t parent = (i - 1) >> 2;
        if (heap[parent].when <= elem.when) break;
        heap[i] = heap[parent];
        i = parent;
    }
    heap[i] = elem;
}

static void tzr_pheap_down(tzr_ptimer_entry *heap, size_t n, size_t i) {
    tzr_ptimer_entry elem = heap[i];
    for (;;) {
        size_t first = (i << 2) + 1;
        if (first >= n) break;
        size_t best = first;
        int64_t best_when = heap[first].when;
        size_t end = first + 4;
        if (end > n) end = n;
        for (size_t c = first + 1; c < end; c++) {
            if (heap[c].when < best_when) {
                best = c;
                best_when = heap[c].when;
            }
        }
        if (elem.when <= best_when) break;
        heap[i] = heap[best];
        i = best;
    }
    heap[i] = elem;
}

static void tzr_pheap_rebuild(tzr_ptimer_entry *heap, size_t n) {
    if (n <= 1) return;
    size_t start = ((n - 1) - 1) >> 2;
    for (size_t i = start + 1; i > 0; i--) tzr_pheap_down(heap, n, i - 1);
}
#endif

#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
static _Atomic int64_t tzr_ptimer_wake_at = -1;
static int tzr_pd_timer_alive(void *pd, int dir, uint64_t seq);
static void tzr_pd_expire(void *pd, int dir, uint64_t seq, tzr_g_list *list);

static void tzr_timerproc_ensure(void) {
    if (atomic_load_explicit(&tzr_timers_started, memory_order_acquire)) return;
    tzr_lock_acquire(&tzr_timers.lock);
    if (!tzr_timers.started) {
        tzr_timer_cond_init(&tzr_timers.wake);
#if defined(_WIN32)
        tzr_hires_init(&tzr_timer_wait, 1);
#endif
        tzr_thread_start(tzr_timerproc, NULL, 0, "cannot start the timer thread");
        tzr_timers.started = 1;
        atomic_store_explicit(&tzr_timers_started, 1, memory_order_release);
    }
    tzr_lock_release(&tzr_timers.lock);
}

static void tzr_ptimer_kick(void) {
    tzr_timerproc_ensure();
    tzr_mutex_lock(&tzr_timers.wake_mutex);
    tzr_timers.kicked = 1;
    tzr_cond_signal(&tzr_timers.wake);
#if defined(_WIN32)
    tzr_hires_wake(&tzr_timer_wait);
#endif
    tzr_mutex_unlock(&tzr_timers.wake_mutex);
}

/* Removes cancelled/expired entries from p->net_timers and rebuilds the 4-ary heap (p->timers_lock held). */
static void tzr_ptimer_compact_locked(tzr_p *p) {
    size_t kept = 0;
    for (size_t i = 0; i < p->net_timers_count; i++) {
        tzr_ptimer_entry e = p->net_timers[i];
        if (tzr_pd_timer_alive(e.pd, e.dir, e.seq)) p->net_timers[kept++] = e;
    }
    p->net_timers_count = kept;
    atomic_store_explicit(&p->net_timers_deleted, 0, memory_order_relaxed);
    tzr_pheap_rebuild(p->net_timers, kept);
    atomic_store_explicit(&p->net_timer0_when, kept > 0 ? p->net_timers[0].when : -1, memory_order_seq_cst);
}

/* Adds a socket wait deadline to p's local 4-ary heap without acquiring tzr_timers.lock. */
static void tzr_ptimer_push(tzr_p *p, int64_t when, void *pd, uint64_t seq, int32_t dir) {
    int became_earliest = 0;
    tzr_lock_acquire(&p->timers_lock);
    if (p->net_timers_count >= 64
        && atomic_load_explicit(&p->net_timers_deleted, memory_order_relaxed) > p->net_timers_count / 2) {
        tzr_ptimer_compact_locked(p);
    }
    if (p->net_timers_count == p->net_timers_cap) {
        size_t next_cap = p->net_timers_cap ? p->net_timers_cap * 2 : 64;
        tzr_ptimer_entry *grown = realloc(p->net_timers, next_cap * sizeof *grown);
        if (grown == NULL) tzr_fatal("out of memory");
        p->net_timers = grown;
        p->net_timers_cap = next_cap;
    }
    int64_t old_min = p->net_timers_count > 0 ? p->net_timers[0].when : -1;
    size_t idx = p->net_timers_count++;
    p->net_timers[idx] = (tzr_ptimer_entry){.when = when, .pd = pd, .seq = seq, .dir = dir, .pad = 0};
    tzr_pheap_up(p->net_timers, idx);
    if (old_min < 0 || p->net_timers[0].when < old_min) {
        atomic_store_explicit(&p->net_timer0_when, p->net_timers[0].when, memory_order_seq_cst);
        became_earliest = 1;
    }
    tzr_lock_release(&p->timers_lock);
    if (became_earliest) {
        int64_t wake_at = atomic_load_explicit(&tzr_ptimer_wake_at, memory_order_seq_cst);
        if (wake_at < 0 || when < wake_at) tzr_ptimer_kick();
    }
}

static int64_t tzr_ptimers_earliest(void) {
    int64_t earliest = -1;
    for (int i = 0; i < tzr_sched.nprocs; i++) {
        int64_t t0 = atomic_load_explicit(&tzr_sched.allp[i]->net_timer0_when, memory_order_seq_cst);
        if (t0 >= 0 && (earliest < 0 || t0 < earliest)) earliest = t0;
    }
    return earliest;
}

/* Fires all due per-P socket deadlines across all Ps, batch-waking expired waiters. */
static int64_t tzr_ptimers_run(void) {
    int64_t now = tzr_nanotime();
    int64_t earliest = -1;
    tzr_g_list wake_list = {0};
    for (int i = 0; i < tzr_sched.nprocs; i++) {
        tzr_p *p = tzr_sched.allp[i];
        int64_t t0 = atomic_load_explicit(&p->net_timer0_when, memory_order_acquire);
        if (t0 < 0) continue;
        if (t0 > now) {
            if (earliest < 0 || t0 < earliest) earliest = t0;
            continue;
        }
        for (;;) {
            tzr_ptimer_entry expired[64];
            size_t nexpired = 0;
            int more = 0;
            tzr_lock_acquire(&p->timers_lock);
            while (p->net_timers_count > 0 && p->net_timers[0].when <= now) {
                tzr_ptimer_entry top = p->net_timers[0];
                size_t last = --p->net_timers_count;
                if (last > 0) {
                    p->net_timers[0] = p->net_timers[last];
                    tzr_pheap_down(p->net_timers, last, 0);
                }
                if (tzr_pd_timer_alive(top.pd, top.dir, top.seq)) {
                    expired[nexpired++] = top;
                    if (nexpired == 64) {
                        more = p->net_timers_count > 0 && p->net_timers[0].when <= now;
                        break;
                    }
                }
            }
            if (!more && p->net_timers_count >= 64
                && atomic_load_explicit(&p->net_timers_deleted, memory_order_relaxed) > p->net_timers_count / 2) {
                tzr_ptimer_compact_locked(p);
            }
            int64_t next_p = p->net_timers_count > 0 ? p->net_timers[0].when : -1;
            atomic_store_explicit(&p->net_timer0_when, next_p, memory_order_seq_cst);
            tzr_lock_release(&p->timers_lock);
            for (size_t k = 0; k < nexpired; k++) {
                tzr_pd_expire(expired[k].pd, expired[k].dir, expired[k].seq, &wake_list);
            }
            if (!more) {
                if (next_p >= 0 && (earliest < 0 || next_p < earliest)) earliest = next_p;
                break;
            }
        }
    }
    if (wake_list.head != NULL) tzr_injectglist(&wake_list);
    return earliest;
}
#endif /* !defined(_WIN32) || defined(TZ_NET_WINSOCK) */
#endif
static int tzr_netwait_post(tzr_netwait *w, int outcome);
enum { TZR_NW_ARMED, TZR_NW_PARKED, TZR_NW_READY, TZR_NW_TIMEDOUT, TZR_NW_CANCELED };

/* Adds t to the heap as PENDING and wakes the thread when t is the earliest (tzr_timers.lock). */
static void tzr_heap_push(tzr_timer *t) {
#if !defined(TZR_JSPI)
    if (!tzr_timers.started) {
        tzr_timer_cond_init(&tzr_timers.wake);
#if defined(_WIN32)
        tzr_hires_init(&tzr_timer_wait, 1);
#endif
        tzr_thread_start(tzr_timerproc, NULL, 0, "cannot start the timer thread");
        tzr_timers.started = 1;
        atomic_store_explicit(&tzr_timers_started, 1, memory_order_release);
    }
#else
    if (tzr_jspi_report == NULL) {
        tzr_jspi_report = tzr_jspi_timers_report;
        tzr_jspi_fire_due = tzr_jspi_fire_timers;
    }
#endif
    if (tzr_timers.count == tzr_timers.capacity) {
        size_t capacity = tzr_timers.capacity ? tzr_timers.capacity * 2 : 64;
        tzr_timer **heap = realloc(tzr_timers.heap, capacity * sizeof *heap);
        if (heap == NULL) tzr_fatal("out of memory");
        tzr_timers.heap = heap;
        tzr_timers.capacity = capacity;
    }
    t->state = TZR_TIMER_PENDING;
    tzr_heap_set(tzr_timers.count, t);
    tzr_heap_up(tzr_timers.count++);
    if (tzr_timers.heap[0] == t) {
#if defined(TZR_JSPI)
        tzr_jspi_timer_set(t->when);
#else
        tzr_mutex_lock(&tzr_timers.wake_mutex);
        tzr_timers.kicked = 1;
        tzr_cond_signal(&tzr_timers.wake);
#if defined(_WIN32)
        tzr_hires_wake(&tzr_timer_wait);
#endif
        tzr_mutex_unlock(&tzr_timers.wake_mutex);
#endif
    }
}

/* Takes the PENDING timer t out of the heap (tzr_timers.lock). */
static void tzr_heap_remove(tzr_timer *t) {
    size_t i = t->index;
    tzr_timer *last = tzr_timers.heap[--tzr_timers.count];
    if (i < tzr_timers.count) {
        tzr_heap_set(i, last);
        tzr_heap_up(i);
        tzr_heap_down(last->index);
    }
}

/* The deadline `ns` from now, saturated at INT64_MAX; a negative wait is now. */
static int64_t tzr_deadline(int64_t now, int64_t ns) {
    if (ns <= 0) return now;
    return now > INT64_MAX - ns ? INT64_MAX : now + ns;
}

/* The pending timers fell by n: with none left, the detector looks again, as a G that a timer woke
 * may have run and parked again while it still saw the timer (R3 allows the order of the locks). */
static void tzr_timers_gone(int64_t n) {
    if (n > 0 && atomic_fetch_sub(&tzr_sched.ntimers, n) == n) tzr_look_again();
}

/* Lists t in `scope`, or takes it out of its scope (tzr_timers.lock). */
static void tzr_timer_list(tzr_timer *t, tzr_scope *scope) {
    t->scope = scope;
    t->scope_prev = NULL;
    t->scope_next = scope->timers;
    if (scope->timers) scope->timers->scope_prev = t;
    scope->timers = t;
}

static void tzr_timer_unlist(tzr_timer *t) {
    if (t->scope == NULL) return;
    if (t->scope_prev) t->scope_prev->scope_next = t->scope_next;
    else t->scope->timers = t->scope_next;
    if (t->scope_next) t->scope_next->scope_prev = t->scope_prev;
    t->scope = NULL;
    t->scope_next = t->scope_prev = NULL;
}

/* Sends the time to a timer's channel without waiting: a receiver takes it, or the buffer of one
 * keeps it, or it is dropped (a receiver that has not taken the last one misses this one). */
static void tzr_timer_offer(tzr_chan *c, int64_t now) {
    (void)tzr_chan_send(c, &now, 0);
}

/* Empties a timer's channel: after a stop or a reset, no time sent before is received (Go 1.23).
 * The item is an i64, which needs no drop. The channel is a program's Channel<i64>, which it may
 * send on too: a sender that waits for room (the buffer of one was full) puts its item in the freed
 * slot and goes on, as a receive would let it, so that no sender waits on a buffer with room. */
static void tzr_timer_discard(tzr_chan *c) {
    tzr_lock_acquire(&c->lock);
    c->count = 0;
    c->sendx = c->recvx = 0;
    tzr_sudog *s = tzr_dequeue(&c->sendq);
    if (s == NULL) {
        tzr_lock_release(&c->lock);
        return;
    }
    memcpy(TZR_CHAN_BUF(c, 0), s->elem, c->elem_size);
    c->sendx = 1 % c->capacity;
    c->count = 1;
    s->success = 1;
    s->g->param = s;
    tzr_ready_unlock(s->g, &c->lock);
}

/* Drops the timer's reference to its channel; the last one frees the block. */
static void tzr_timer_unref(tzr_chan *c, void (*release)(void *)) {
    if (atomic_fetch_sub_explicit(&c->refs, 1, memory_order_acq_rel) == 1) release(c);
}

/* Defined with the contexts below: cancels a context whose deadline passed, and lets go of its
 * timer's reference. */
static void tzr_ctx_expire(void *ctx);

/* Fires the timers that are due, in batches: a FUNC timer's spawn and a context's expiry end a batch
 * and run outside the timers' lock. Returns the next deadline (-1: none) once nothing more is due.
 * The timer thread calls it, and tsuzuri_tz_fire on WebAssembly (TZ09). */
static int64_t tzr_timers_run(void) {
    for (;;) {
        tzr_lock_acquire(&tzr_timers.lock);
        int64_t now = tzr_nanotime();
        int64_t gone = 0;
        tzr_scope *spawn_scope = NULL;
        void (*spawn_code)(void *) = NULL;
        void *spawn_env = NULL;
        void *expired = NULL;
        tzr_scope *expired_scope = NULL;
        while (tzr_timers.count > 0 && tzr_timers.heap[0]->when <= now && spawn_code == NULL && expired == NULL) {
            tzr_timer *top = tzr_timers.heap[0];
            tzr_heap_remove(top);
            top->state = TZR_TIMER_FIRED;
            gone++;
            switch (top->kind) {
            case TZR_TIMER_WAKE:
                tzr_ready(top->g); /* the G may run and leave `top` (its stack frame) at once */
                break;
            case TZR_TIMER_NET:
                /* the G takes this lock before it leaves `top`, so it is there until the lock goes */
                tzr_netwait_post(top->net, TZR_NW_TIMEDOUT);
                break;
            case TZR_TIMER_SEND:
                tzr_timer_offer(top->chan, now);
                tzr_timer_unlist(top);
                if (!top->handle) {
                    tzr_timer_unref(top->chan, top->release);
                    free(top);
                }
                break;
            case TZR_TIMER_TICK:
                if (!top->handle && atomic_load(&top->chan->refs) == 1) {
                    /* Time.tick: nobody else holds the channel, so nobody can receive again */
                    tzr_timer_unlist(top);
                    tzr_timer_unref(top->chan, top->release);
                    free(top);
                    break;
                }
                tzr_timer_offer(top->chan, now); /* dropped when the receiver has not taken the last one */
                top->when = top->when > INT64_MAX - top->period ? INT64_MAX : top->when + top->period;
                if (top->when <= now) top->when = tzr_deadline(now, top->period); /* late: from now */
                tzr_heap_push(top);
                gone--;
                break;
            case TZR_TIMER_CTX:
                /* cancelled outside the timers' lock (D3 of TZ07), with the timer's reference; until
                 * that is over, the expiry counts in the boundary, whose end waits for it (the done
                 * channel's block is the program's) */
                expired_scope = top->scope;
                if (expired_scope) tzr_scope_hold(expired_scope);
                tzr_timer_unlist(top);
                expired = top->ctx;
                break;
            default: /* FUNC: it pends only with its function */
                spawn_scope = top->scope ? top->scope : &tzr_root_scope;
                spawn_code = top->run;
                spawn_env = top->box;
                top->box = NULL;
                tzr_timer_unlist(top);
                /* counted before the lock goes, so that the end of its boundary waits for it */
                tzr_spawn_reserve(spawn_scope);
                break;
            }
        }
        int64_t next = tzr_timers.count > 0 ? tzr_timers.heap[0]->when : -1;
        tzr_lock_release(&tzr_timers.lock);
        if (spawn_code != NULL) {
            /* the stack and the M it may start are not made under the timers' lock */
            tzr_spawn(spawn_scope, spawn_code, spawn_env, 1);
            tzr_timers_gone(gone);
            continue;
        }
        if (expired != NULL) {
            tzr_ctx_expire(expired);
            if (expired_scope) tzr_scope_release(expired_scope);
            tzr_timers_gone(gone);
            continue;
        }
        tzr_timers_gone(gone);
        return next;
    }
}

#if defined(TZR_JSPI)
/* The glue's timer is spent, so the next deadline is told whatever it is. */
static void tzr_jspi_fire_timers(void) {
    tzr_jspi_deadline = -2;
    tzr_jspi_timer_set(tzr_timers_run());
}

/* tsuzuri_tz_fire (tzroutine-jspi.ll) calls it on the scheduler's stack when the glue's setTimeout
 * comes. Before the first timer there is nothing to fire (tzr_jspi_fire_due). */
TZR_API void tzr_jspi_fire(void) {
    void (*fire)(void) = tzr_jspi_fire_due;
    if (fire != NULL) fire();
}
#else
static void *tzr_timerproc(void *arg) {
    (void)arg;
    for (;;) {
        int64_t next = tzr_timers_run();
#if !defined(_WIN32) || defined(TZ_NET_WINSOCK)
        int64_t next_net = tzr_ptimers_run();
        if (next_net >= 0 && (next < 0 || next_net < next)) next = next_net;
        /* Dekker with tzr_ptimer_push: publish wake target before re-scanning Ps. */
        int restart = 0;
        for (;;) {
            atomic_store_explicit(&tzr_ptimer_wake_at, next, memory_order_seq_cst);
            int64_t rescan = tzr_ptimers_earliest();
            if (rescan < 0 || (next >= 0 && rescan >= next)) break;
            if (rescan <= tzr_nanotime()) {
                restart = 1;
                break;
            }
            next = rescan;
        }
        if (restart) continue;
#endif
        tzr_mutex_lock(&tzr_timers.wake_mutex);
        if (!tzr_timers.kicked) {
            if (next < 0) {
#if defined(_WIN32)
                tzr_hires_wait(&tzr_timer_wait, &tzr_timers.wake, &tzr_timers.wake_mutex, -1);
#else
                tzr_cond_wait_for(&tzr_timers.wake, &tzr_timers.wake_mutex, -1);
#endif
            } else {
                /* the clock again: firing the batch above took time, and an overdue deadline waits not at all */
                int64_t left = next - tzr_nanotime();
#if defined(_WIN32)
                if (left > 0) tzr_hires_wait(&tzr_timer_wait, &tzr_timers.wake, &tzr_timers.wake_mutex, left);
#else
                if (left > 0) tzr_cond_wait_for(&tzr_timers.wake, &tzr_timers.wake_mutex, left);
#endif
            }
        }
#if defined(_WIN32)
        else tzr_hires_clear_wake(&tzr_timer_wait);
#endif
        tzr_timers.kicked = 0;
        tzr_mutex_unlock(&tzr_timers.wake_mutex);
    }
    return NULL;
}
#endif

static void tzr_unlock_timers(void *arg) {
    (void)arg;
    tzr_lock_release(&tzr_timers.lock);
}

TZR_API int32_t tsuzuri_tz_sleep(int64_t ns) {
    if (ns <= 0) {
        tsuzuri_tz_yield();
        return 0;
    }
    tzr_start();
    tzr_timer t = {.when = tzr_deadline(tzr_nanotime(), ns), .kind = TZR_TIMER_WAKE, .g = tzr_current()};
    tzr_lock_acquire(&tzr_timers.lock);
    tzr_heap_push(&t);
    atomic_fetch_add(&tzr_sched.ntimers, 1);
    return tzr_park(tzr_unlock_timers, NULL, "Time.sleep");
}

#if !defined(TZR_JSPI)
static int32_t tzr_sleep_if_routine(int64_t ns) {
    tzr_m *m = tzr_this_m();
    if (m == NULL || m->curg == NULL) return 0; /* a thread: os.c stops it */
    tsuzuri_tz_sleep(ns);
    return 1;
}
#endif

/* Lists t in `scope` and puts it in the heap as PENDING, or leaves it DORMANT (TZ07). */
static void tzr_timer_arm(tzr_timer *t, tzr_scope *scope, int dormant) {
    tzr_lock_acquire(&tzr_timers.lock);
    tzr_timer_list(t, scope);
    if (dormant) {
        t->state = TZR_TIMER_DORMANT;
    } else {
        tzr_heap_push(t);
        atomic_fetch_add(&tzr_sched.ntimers, 1);
    }
    tzr_lock_release(&tzr_timers.lock);
}

/* Takes the waiting timer t out of the heap or out of its dormancy (tzr_timers.lock) and leaves it
 * STOPPED. It is unlisted too, unless it is a FUNC timer: that one keeps its function for a reset,
 * and so stays listed in its boundary, whose end drops the function that never ran. Returns 0 when
 * it was not waiting, 1 when it was dormant and 2 when it pended (and counted in ntimers). */
static int tzr_timer_take(tzr_timer *t) {
    int taken = t->state == TZR_TIMER_PENDING ? 2 : t->state == TZR_TIMER_DORMANT ? 1 : 0;
    if (taken == 2) tzr_heap_remove(t);
    if (taken) {
        t->state = TZR_TIMER_STOPPED;
        if (t->kind != TZR_TIMER_FUNC) tzr_timer_unlist(t);
    }
    return taken;
}

/* The G's boundary, which lists the timers that it makes. */
static tzr_scope *tzr_timer_scope(tzr_g *g) { return tzr_spawn_scope(g)->boundary; }

/* Time.after, Time.tick, Timer.create, Ticker.create and Time.after_func (TZ05). `block` is the
 * channel's block (the 128-byte header and one i64), which the generated code allocates so that
 * the allocation is counted as the program's; the runtime frees it with `release` when it drops
 * the last reference. A timer without a handle holds the second reference of a channel that the
 * caller keeps the first of; a handle's record holds the only one, and a FUNC timer's channel is
 * closed at once (Timer.channel of an after_func). Returns the record. */
static tzr_timer *tzr_timer_record(void *block, void (*release)(void *), int64_t ns, int64_t period, int32_t kind,
                                   int32_t handle, void (*run)(void *), void (*drop)(void *), void *box) {
    tzr_start();
    tzr_chan *c = block;
    tsuzuri_tz_chan_init(c, (int64_t)sizeof(int64_t), 1);
    if (!handle) atomic_store(&c->refs, 2);
    if (kind == TZR_TIMER_FUNC) c->closed = 1;
    tzr_timer *t = calloc(1, sizeof *t);
    if (t == NULL) tzr_fatal("out of memory");
    t->when = tzr_deadline(tzr_nanotime(), ns);
    t->period = period;
    t->kind = kind;
    t->handle = handle;
    t->chan = c;
    t->release = release;
    t->run = run;
    t->drop = drop;
    t->box = box;
    return t;
}

TZR_API void *tsuzuri_tz_timer_new(void *block, void (*release)(void *), int64_t ns, int64_t period, int32_t kind,
                                   int32_t handle, void (*run)(void *), void (*drop)(void *), void *box) {
    tzr_timer *t = tzr_timer_record(block, release, ns, period, kind, handle, run, drop, box);
    tzr_timer_arm(t, tzr_timer_scope(tzr_current()), 0);
    return t;
}

/* Timer.channel and Ticker.channel: one more handle of the record's channel. */
TZR_API void *tsuzuri_tz_timer_chan(void *timer) {
    tzr_chan *c = ((tzr_timer *)timer)->chan;
    tsuzuri_tz_chan_share(c);
    return c;
}

/* Timer.stop and Ticker.stop: returns 1 when the timer was pending. Its channel keeps no time that
 * it sent before (Go 1.23); a FUNC timer keeps its function for a reset, and so stays listed in its
 * boundary, whose end drops the function that never ran. */
TZR_API int32_t tsuzuri_tz_timer_stop(void *timer) {
    tzr_timer *t = timer;
    tzr_lock_acquire(&tzr_timers.lock);
    int taken = tzr_timer_take(t);
    if (t->kind != TZR_TIMER_FUNC) tzr_timer_discard(t->chan);
    tzr_lock_release(&tzr_timers.lock);
    if (taken == 2) tzr_timers_gone(1);
    return taken != 0;
}

/* Timer.reset and Ticker.reset: the timer fires `ns` from now (a ticker every `ns` from then on),
 * listed in the caller's boundary. Returns 1 when it was pending. A FUNC timer whose function has
 * run or was dropped has nothing to start: it stays as it is and returns 0. */
TZR_API int32_t tsuzuri_tz_timer_reset(void *timer, int64_t ns) {
    tzr_timer *t = timer;
    int64_t when = tzr_deadline(tzr_nanotime(), ns);
    tzr_scope *scope = tzr_timer_scope(tzr_current());
    tzr_lock_acquire(&tzr_timers.lock);
    if (t->kind == TZR_TIMER_FUNC && t->box == NULL) {
        tzr_lock_release(&tzr_timers.lock);
        return 0;
    }
    int taken = tzr_timer_take(t);
    tzr_timer_unlist(t);
    if (t->kind != TZR_TIMER_FUNC) tzr_timer_discard(t->chan);
    t->when = when;
    if (t->kind == TZR_TIMER_TICK) t->period = ns;
    tzr_timer_list(t, scope);
    tzr_heap_push(t);
    if (taken != 2) atomic_fetch_add(&tzr_sched.ntimers, 1);
    tzr_lock_release(&tzr_timers.lock);
    return taken != 0;
}

/* Starts a dormant timer now, in the boundary that it is listed in (TZ07: a context's cancel starts
 * the functions of Context.after_func). A timer that is not dormant stays as it is. */
static void tzr_timer_wake(tzr_timer *t) {
    tzr_lock_acquire(&tzr_timers.lock);
    if (t->state == TZR_TIMER_DORMANT) {
        t->when = tzr_nanotime();
        tzr_heap_push(t);
        atomic_fetch_add(&tzr_sched.ntimers, 1);
    }
    tzr_lock_release(&tzr_timers.lock);
}

/* The drop of a Timer or Ticker handle: stops the timer, drops a FUNC timer's function that has not
 * run, drops the record's reference to the channel and frees the record. */
TZR_API void tsuzuri_tz_timer_free(void *timer) {
    tzr_timer *t = timer;
    tzr_lock_acquire(&tzr_timers.lock);
    int taken = tzr_timer_take(t);
    tzr_timer_unlist(t);
    void *box = t->box;
    t->box = NULL;
    tzr_lock_release(&tzr_timers.lock);
    if (taken == 2) tzr_timers_gone(1);
    if (box) t->drop(box);
    tzr_timer_unref(t->chan, t->release);
    free(t);
}

/* ---------------------------------------------------------------- netpoller (TZ08) */

/* Net's waits (tz_net_wait of src/runtime/net.c) on a tzroutine stop the G only: the G registers its
 * socket with one netpoller thread (kqueue on macOS and the BSDs, epoll on Linux), which wakes it when
 * the socket is ready; a deadline is a NET timer of the heap, on the G's stack like a WAKE timer. A
 * thread that is not a tzroutine, and a wait that the netpoller cannot take, polls in net.c.
 *
 * A wait is settled once (tzr_netwait_post): READY by the netpoller or by a close of its socket, or
 * TIMEDOUT by its timer. The G arms it and then parks with tzr_netwait_commit as the unlock of
 * tzr_park: a wait settled before the G was off its stack makes the commit wake the G at once, and a
 * waker that settles a parked wait wakes the G itself. A waker reads the record only while it is
 * linked to its descriptor (the netpoller, under the descriptor's lock) or while its timer is in the
 * heap (the timer thread, under tzr_timers.lock); the G takes both locks after it wakes, before it
 * leaves the record. */
struct tzr_netwait {
    tzr_g *g;
    _Atomic int state;
    tzr_timer timer;
#if defined(TZ_NET_WINSOCK)
    struct tzr_netwait *next;
    uint64_t timer_seq;
    tzr_p *timer_p;
#endif
};

static int tzr_netwait_post(tzr_netwait *w, int outcome) {
    tzr_g *g = w->g;
    int s = atomic_load(&w->state);
    while (s == TZR_NW_ARMED || s == TZR_NW_PARKED) {
        if (atomic_compare_exchange_weak(&w->state, &s, outcome)) {
            if (s == TZR_NW_PARKED) tzr_ready(g);
            return 1;
        }
    }
    return 0;
}

#if (!defined(_WIN32) && !defined(TZR_JSPI)) || defined(TZ_NET_WINSOCK)
static int tzr_netwait_post_collect(tzr_netwait *w, int outcome, tzr_g_list *list) {
    tzr_g *g = w->g;
    int s = atomic_load_explicit(&w->state, memory_order_acquire);
    while (s == TZR_NW_ARMED || s == TZR_NW_PARKED) {
        if (atomic_compare_exchange_weak_explicit(&w->state, &s, outcome,
                                                  memory_order_acq_rel, memory_order_acquire)) {
            if (s == TZR_NW_PARKED) tzr_glist_push(list, g);
            return 1;
        }
    }
    return 0;
}

static void tzr_netwait_commit(void *arg) {
    tzr_netwait *w = arg;
    tzr_g *g = w->g;
    int s = TZR_NW_ARMED;
    if (!atomic_compare_exchange_strong_explicit(&w->state, &s, TZR_NW_PARKED,
                                                 memory_order_acq_rel, memory_order_acquire)) {
        tzr_ready(g); /* settled already */
    }
}

typedef struct tzr_ctx_netwait {
    void *ctx;
    void *pd;
    tzr_netwait *w;
    int dir;
    int listed;
    tzr_lock done;
    struct tzr_ctx_netwait *next, *prev;
} tzr_ctx_netwait;

static int tzr_ctx_register_netwait(void *ctx, tzr_ctx_netwait *nw, void *pd, int dir, tzr_netwait *w);
static void tzr_ctx_unregister_netwait(void *ctx, tzr_ctx_netwait *nw);
#endif

#if !defined(_WIN32) && !defined(TZR_JSPI)
/* PR26: permanent edge-triggered poll descriptor per fd (cache-line aligned to avoid false sharing
 * between adjacent fds). Each descriptor keeps a generation (`seq`), remembered edge readiness
 * (`ready[2]`), active waiters (`waiter[2]`), and lock-free per-P timer cancellation sequences
 * (`timer_seq[2]`: odd while a per-P timer is active, even otherwise). Records are never freed. */
typedef struct {
    tzr_lock lock;
    uint32_t seq[2];            /* kqueue: per dir; epoll: seq[0] for the descriptor (never 0 when armed) */
    int64_t registered_handle;  /* net.c handle permanently armed on this fd, or 0 */
    tzr_netwait *waiter[2];     /* 0 reader, 1 writer */
    _Atomic uint64_t taker_id[2]; /* last G id handed readiness (never reused) */
    _Atomic uint64_t timer_seq[2]; /* odd = active deadline in timer_p[dir], even = inactive */
    tzr_p *timer_p[2];          /* owner P whose net_timers heap holds the active deadline */
    _Atomic uint8_t registered; /* kqueue: bit 0=READ, bit 1=WRITE; epoll: 1 when in epoll set */
    _Atomic uint8_t ready[2];   /* remembered edge-triggered readiness while no waiter was parked */
    _Atomic uint8_t waiting[2]; /* 1 while waiter[dir] != NULL (lockless fast check for Linux UDP) */
    uint8_t cache_pad[35];      /* pads to 128 B (1 Apple Silicon / 2 x86-64 cache lines) without over-alignment */
} tzr_pd;
_Static_assert(sizeof(tzr_pd) == 128, "tzr_pd is padded to a 128-byte cache-line stride");

#define TZR_PD_CHUNK 1024
#define TZR_PD_CHUNKS 16384 /* descriptors below 16 Mi; a larger one polls */
#define TZR_NETPOLL_BATCH 128
static _Atomic(tzr_pd *) tzr_pd_chunks[TZR_PD_CHUNKS];
static tzr_lock tzr_pd_grow;

#if defined(TZR_TEST_INTROSPECTION)
static _Atomic int64_t tzr_netpoll_arm_syscalls;
#endif

static tzr_pd *tzr_pd_of(intptr_t fd, int make) {
    if (fd < 0 || fd >= (intptr_t)TZR_PD_CHUNK * TZR_PD_CHUNKS) return NULL;
    size_t chunk = (size_t)fd / TZR_PD_CHUNK;
    tzr_pd *pds = atomic_load_explicit(&tzr_pd_chunks[chunk], memory_order_acquire);
    if (pds == NULL && make) {
        tzr_lock_acquire(&tzr_pd_grow);
        pds = atomic_load_explicit(&tzr_pd_chunks[chunk], memory_order_relaxed);
        if (pds == NULL) {
            pds = calloc(TZR_PD_CHUNK, sizeof *pds);
            if (pds != NULL) atomic_store_explicit(&tzr_pd_chunks[chunk], pds, memory_order_release);
        }
        tzr_lock_release(&tzr_pd_grow);
    }
    return pds ? &pds[(size_t)fd % TZR_PD_CHUNK] : NULL;
}

static uint32_t tzr_next_seq(uint32_t seq) {
    seq = (seq + 1u) & 0x7FFFFFFFu;
    if (seq == 0u || seq == 0x7FFFFFFFu) seq = 1u;
    return seq;
}

static uint64_t tzr_pd_key(intptr_t fd, uint32_t seq) { return ((uint64_t)(uint32_t)fd << 32) | seq; }

static tzr_once tzr_netpoll_once = TZR_ONCE_INIT;
static _Atomic int tzr_netpoll_state; /* 0 not started, 1 running, 2 cannot start (net.c polls) */
static _Atomic int tzr_netpoll_nonblock_busy;
static int tzr_netpoll_fd = -1;

static int tzr_netpoll_should_poll(void) {
    return atomic_load_explicit(&tzr_sched.nnetwait, memory_order_relaxed) > 0
           && atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) == 1;
}

/* Marks any active per-P deadline timer for (pd, dir) as cancelled (pd->lock held). */
static void tzr_pd_cancel_timer_locked(tzr_pd *pd, int dir) {
    uint64_t ts = atomic_load_explicit(&pd->timer_seq[dir], memory_order_relaxed);
    if (ts & 1u) {
        atomic_store_explicit(&pd->timer_seq[dir], ts + 1u, memory_order_release);
        tzr_p *tp = pd->timer_p[dir];
        pd->timer_p[dir] = NULL;
        if (tp != NULL) atomic_fetch_add_explicit(&tp->net_timers_deleted, 1, memory_order_relaxed);
    }
}

static int tzr_pd_timer_alive(void *opaque, int dir, uint64_t seq) {
    tzr_pd *pd = opaque;
    return atomic_load_explicit(&pd->timer_seq[dir], memory_order_acquire) == seq;
}

static void tzr_pd_expire(void *opaque, int dir, uint64_t seq, tzr_g_list *list) {
    tzr_pd *pd = opaque;
    tzr_lock_acquire(&pd->lock);
    if (atomic_load_explicit(&pd->timer_seq[dir], memory_order_relaxed) == seq) {
        atomic_store_explicit(&pd->timer_seq[dir], seq + 1u, memory_order_release);
        pd->timer_p[dir] = NULL;
        tzr_netwait *w = pd->waiter[dir];
        if (w != NULL) {
            pd->waiter[dir] = NULL;
            atomic_store_explicit(&pd->waiting[dir], 0, memory_order_release);
            (void)tzr_netwait_post_collect(w, TZR_NW_TIMEDOUT, list);
        }
    }
    tzr_lock_release(&pd->lock);
}

/* Records an edge-triggered readiness notification for (pd, dir) (pd->lock held). */
static void tzr_pd_ready(tzr_pd *pd, int dir, tzr_g_list *list) {
    tzr_netwait *w = pd->waiter[dir];
    if (w == NULL) {
        atomic_store_explicit(&pd->ready[dir], 1, memory_order_release);
        return;
    }
    pd->waiter[dir] = NULL;
    atomic_store_explicit(&pd->waiting[dir], 0, memory_order_release);
    atomic_store_explicit(&pd->taker_id[dir], w->g->id, memory_order_release);
    tzr_pd_cancel_timer_locked(pd, dir);
    if (!tzr_netwait_post_collect(w, TZR_NW_READY, list)) {
        /* Timer already settled w as TIMEDOUT; preserve edge readiness for the next wait. */
        atomic_store_explicit(&pd->ready[dir], 1, memory_order_release);
    }
}

/* Wakes the waiter of (pd, dir) on close without setting edge readiness (pd->lock held). */
static void tzr_pd_wake_close(tzr_pd *pd, int dir, tzr_g_list *list) {
    tzr_netwait *w = pd->waiter[dir];
    if (w == NULL) return;
    pd->waiter[dir] = NULL;
    atomic_store_explicit(&pd->waiting[dir], 0, memory_order_release);
    tzr_pd_cancel_timer_locked(pd, dir);
    (void)tzr_netwait_post_collect(w, TZR_NW_READY, list);
}

#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__NetBSD__) || defined(__OpenBSD__)
static int tzr_pd_is_armed(const tzr_pd *pd, int dir, int64_t handle) {
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    return handle != 0 && pd->registered_handle == handle && (reg & (uint8_t)(1u << dir)) != 0;
}

/* Registers permanent edge-triggered filters (EV_ADD | EV_CLEAR) on kqueue (pd->lock held). */
static int tzr_netpoll_arm(tzr_pd *pd, intptr_t fd, int dir, int64_t handle) {
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    if (handle != 0 && pd->registered_handle != handle) {
        atomic_store_explicit(&pd->ready[0], 0, memory_order_release);
        atomic_store_explicit(&pd->ready[1], 0, memory_order_release);
        reg = 0;
        atomic_store_explicit(&pd->registered, 0, memory_order_release);
    } else if (handle == 0) {
        atomic_store_explicit(&pd->ready[dir], 0, memory_order_release);
        if (!reg) atomic_store_explicit(&pd->ready[1 - dir], 0, memory_order_release);
    }
    if (handle != 0 && reg == 0) {
        uint32_t s0 = tzr_next_seq(pd->seq[0]);
        uint32_t s1 = tzr_next_seq(pd->seq[1]);
        struct kevent changes[2];
        EV_SET(&changes[0], (uintptr_t)fd, EVFILT_READ, EV_ADD | EV_CLEAR, 0, 0,
               (void *)(uintptr_t)tzr_pd_key(fd, s0));
        EV_SET(&changes[1], (uintptr_t)fd, EVFILT_WRITE, EV_ADD | EV_CLEAR, 0, 0,
               (void *)(uintptr_t)tzr_pd_key(fd, s1));
#if defined(TZR_TEST_INTROSPECTION)
        atomic_fetch_add_explicit(&tzr_netpoll_arm_syscalls, 1, memory_order_relaxed);
#endif
        if (kevent(tzr_netpoll_fd, changes, 2, NULL, 0, NULL) == 0) {
            pd->seq[0] = s0;
            pd->seq[1] = s1;
            atomic_store_explicit(&pd->registered, 3u, memory_order_release);
            pd->registered_handle = handle;
            return 0;
        }
    }
    uint32_t seq = tzr_next_seq(pd->seq[dir]);
    struct kevent change;
    EV_SET(&change, (uintptr_t)fd, dir ? EVFILT_WRITE : EVFILT_READ, EV_ADD | EV_CLEAR, 0, 0,
           (void *)(uintptr_t)tzr_pd_key(fd, seq));
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_netpoll_arm_syscalls, 1, memory_order_relaxed);
#endif
    if (kevent(tzr_netpoll_fd, &change, 1, NULL, 0, NULL) != 0) return -1;
    pd->seq[dir] = seq;
    atomic_store_explicit(&pd->registered, (uint8_t)(reg | (uint8_t)(1u << dir)), memory_order_release);
    pd->registered_handle = handle;
    return 0;
}

static void tzr_netpoll_delete(tzr_pd *pd, intptr_t fd) {
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    if (!reg) return;
    struct kevent dels[2];
    int ndel = 0;
    if (reg & 1u) EV_SET(&dels[ndel++], (uintptr_t)fd, EVFILT_READ, EV_DELETE, 0, 0, NULL);
    if (reg & 2u) EV_SET(&dels[ndel++], (uintptr_t)fd, EVFILT_WRITE, EV_DELETE, 0, 0, NULL);
    if (ndel > 0) (void)kevent(tzr_netpoll_fd, dels, ndel, NULL, 0, NULL);
}

static void tzr_netpoll(int64_t delay_ns, tzr_g_list *list) {
    int nonblock = delay_ns == 0;
    if (nonblock) {
        int expected = 0;
        if (!atomic_compare_exchange_strong_explicit(&tzr_netpoll_nonblock_busy, &expected, 1,
                                                     memory_order_acquire, memory_order_relaxed))
            return;
    }
    struct kevent events[TZR_NETPOLL_BATCH];
    struct timespec zero = {0, 0};
    int n = kevent(tzr_netpoll_fd, NULL, 0, events, TZR_NETPOLL_BATCH, nonblock ? &zero : NULL);
    if (nonblock) atomic_store_explicit(&tzr_netpoll_nonblock_busy, 0, memory_order_release);
    for (int i = 0; i < n; i++) {
        uint64_t key = (uint64_t)(uintptr_t)events[i].udata;
        int dir = events[i].filter == EVFILT_WRITE;
        tzr_pd *pd = tzr_pd_of((intptr_t)(key >> 32), 0);
        if (pd == NULL) continue;
        tzr_lock_acquire(&pd->lock);
        if (pd->seq[dir] == (uint32_t)key) tzr_pd_ready(pd, dir, list);
        tzr_lock_release(&pd->lock);
    }
}

static int tzr_netpoll_open(void) {
    int kq = kqueue();
    if (kq >= 0 && fcntl(kq, F_SETFD, FD_CLOEXEC) != 0) {
        close(kq);
        kq = -1;
    }
    return kq;
}
#if defined(TZR_TEST_INTROSPECTION)
static __attribute__((unused)) const char *tzr_netpoll_backend_name(void) { return "kqueue"; }
#endif
#else
/* PR21 Phase 2: Linux io_uring backend (zero liburing dependency, raw syscalls + mmap, permanent
 * multishot IORING_OP_POLL_ADD for handle != 0, oneshot POLL_ADD for handle == 0, zero-syscall CQ
 * ring peek in tzr_findrunnable) with automatic transparent fallback to permanent ET epoll when
 * io_uring_setup or multishot POLL_ADD is unavailable or TSUZURI_NETPOLL=epoll is set. */
#ifndef __NR_io_uring_setup
#define __NR_io_uring_setup 425
#endif
#ifndef __NR_io_uring_enter
#define __NR_io_uring_enter 426
#endif
#ifndef __NR_io_uring_register
#define __NR_io_uring_register 427
#endif

#define TZR_IORING_OFF_SQ_RING      0ULL
#define TZR_IORING_OFF_SQES         0x10000000ULL
#define TZR_IORING_SETUP_CQSIZE     (1u << 3)
#define TZR_IORING_FEAT_SINGLE_MMAP (1u << 0)
#define TZR_IORING_FEAT_NODROP      (1u << 1)
#define TZR_IORING_ENTER_GETEVENTS  (1u << 0)
#define TZR_IORING_OP_POLL_ADD      6u
#define TZR_IORING_OP_ASYNC_CANCEL  14u
#define TZR_IORING_POLL_ADD_MULTI   (1u << 0)
#define TZR_IORING_CQE_F_MORE       (1u << 1)
#define TZR_URING_UD_IGNORE         0ULL
#define TZR_URING_UD_PROBE          UINT64_MAX
#define TZR_URING_UD_WAKE           (UINT64_MAX - 1ULL)
#define TZR_URING_CANCEL_INLINE     64u

typedef struct {
    uint32_t head;
    uint32_t tail;
    uint32_t ring_mask;
    uint32_t ring_entries;
    uint32_t flags;
    uint32_t dropped;
    uint32_t array;
    uint32_t resv1;
    uint64_t user_addr;
} tzr_io_sqring_offsets;
_Static_assert(sizeof(tzr_io_sqring_offsets) == 40, "io_sqring_offsets ABI size");

typedef struct {
    uint32_t head;
    uint32_t tail;
    uint32_t ring_mask;
    uint32_t ring_entries;
    uint32_t overflow;
    uint32_t cqes;
    uint32_t flags;
    uint32_t resv1;
    uint64_t user_addr;
} tzr_io_cqring_offsets;
_Static_assert(sizeof(tzr_io_cqring_offsets) == 40, "io_cqring_offsets ABI size");

typedef struct {
    uint32_t sq_entries;
    uint32_t cq_entries;
    uint32_t flags;
    uint32_t sq_thread_cpu;
    uint32_t sq_thread_idle;
    uint32_t features;
    uint32_t wq_fd;
    uint32_t resv[3];
    tzr_io_sqring_offsets sq_off;
    tzr_io_cqring_offsets cq_off;
} tzr_io_uring_params;
_Static_assert(sizeof(tzr_io_uring_params) == 120, "io_uring_params ABI size");

typedef struct {
    uint8_t opcode;
    uint8_t flags;
    uint16_t ioprio;
    int32_t fd;
    uint64_t off;
    uint64_t addr;
    uint32_t len;
    uint32_t op_flags;
    uint64_t user_data;
    uint16_t buf_index;
    uint16_t personality;
    int32_t splice_fd_in;
    uint64_t pad2[2];
} tzr_io_uring_sqe;
_Static_assert(sizeof(tzr_io_uring_sqe) == 64, "io_uring_sqe ABI size");

typedef struct {
    uint64_t user_data;
    int32_t res;
    uint32_t flags;
} tzr_io_uring_cqe;
_Static_assert(sizeof(tzr_io_uring_cqe) == 16, "io_uring_cqe ABI size");

static struct {
    int ring_fd;
    int wake_fd;
    void *ring_ptr;
    size_t ring_sz;
    tzr_io_uring_sqe *sqes;
    size_t sqes_sz;
    _Atomic uint32_t *sq_head;
    _Atomic uint32_t *sq_tail;
    uint32_t sq_mask;
    uint32_t sq_entries;
    uint32_t *sq_array;
    _Atomic uint32_t *cq_head;
    _Atomic uint32_t *cq_tail;
    uint32_t cq_mask;
    tzr_io_uring_cqe *cqes;
    tzr_lock sq_lock;
    tzr_lock cq_lock;
    uint64_t cancel_inline[TZR_URING_CANCEL_INLINE];
    uint64_t *cancel_retry;
    uint32_t cancel_retry_cap;
    _Atomic uint32_t cancel_retry_len;
    _Atomic int wake_armed;
} tzr_uring = {.ring_fd = -1, .wake_fd = -1};

static int tzr_linux_use_uring;

static int tzr_uring_submit_one_locked(const tzr_io_uring_sqe *sqe) {
    uint32_t tail = 0u;
    uint32_t to_submit = 0u;
    for (;;) {
        tail = atomic_load_explicit(tzr_uring.sq_tail, memory_order_relaxed);
        uint32_t head = atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire);
        uint32_t pending = tail - head;
        if (pending < tzr_uring.sq_entries) {
            uint32_t idx = tail & tzr_uring.sq_mask;
            tzr_uring.sqes[idx] = *sqe;
            tzr_uring.sq_array[idx] = idx;
            atomic_store_explicit(tzr_uring.sq_tail, tail + 1u, memory_order_release);
            to_submit = pending + 1u;
            break;
        }
        long flushed;
        do {
            flushed = syscall(__NR_io_uring_enter, tzr_uring.ring_fd, pending, 0u, 0u, (void *)NULL, (size_t)0);
        } while (flushed < 0 && errno == EINTR);
        if (flushed < 0) return -1;
        tzr_os_yield();
    }
    long entered;
    do {
        entered = syscall(__NR_io_uring_enter, tzr_uring.ring_fd, to_submit, 0u, 0u, (void *)NULL, (size_t)0);
    } while (entered < 0 && errno == EINTR);
    uint32_t cur_head = atomic_load_explicit(tzr_uring.sq_head, memory_order_acquire);
    uint32_t remaining = (uint32_t)((tail + 1u) - cur_head);
    int ok = entered >= 0 && remaining == 0u;
    if (!ok && remaining > 0u && remaining <= to_submit) {
        atomic_store_explicit(tzr_uring.sq_tail, tail, memory_order_release);
    }
    return ok ? 0 : -1;
}

static void tzr_uring_flush_cancels_locked(void) {
    uint32_t n = atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_relaxed);
    uint32_t i = 0u;
    while (i < n) {
        tzr_io_uring_sqe sqe;
        memset(&sqe, 0, sizeof sqe);
        sqe.opcode = TZR_IORING_OP_ASYNC_CANCEL;
        sqe.addr = tzr_uring.cancel_retry[i];
        sqe.op_flags = 0u;
        sqe.user_data = TZR_URING_UD_IGNORE;
        if (tzr_uring_submit_one_locked(&sqe) != 0) break;
        i++;
    }
    if (i > 0u) {
        uint32_t rem = n - i;
        if (rem > 0u) {
            memmove(tzr_uring.cancel_retry, tzr_uring.cancel_retry + i, (size_t)rem * sizeof(uint64_t));
        } else if (tzr_uring.cancel_retry != NULL && tzr_uring.cancel_retry != tzr_uring.cancel_inline) {
            free(tzr_uring.cancel_retry);
            tzr_uring.cancel_retry = tzr_uring.cancel_inline;
            tzr_uring.cancel_retry_cap = TZR_URING_CANCEL_INLINE;
        }
        atomic_store_explicit(&tzr_uring.cancel_retry_len, rem, memory_order_release);
    }
}

static void tzr_uring_flush_cancels(void) {
    if (atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) == 0u) return;
    tzr_lock_acquire(&tzr_uring.sq_lock);
    if (atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_relaxed) > 0u) {
        tzr_uring_flush_cancels_locked();
    }
    tzr_lock_release(&tzr_uring.sq_lock);
}

static int tzr_uring_submit_one(const tzr_io_uring_sqe *sqe) {
    tzr_lock_acquire(&tzr_uring.sq_lock);
    if (atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_relaxed) > 0u) {
        tzr_uring_flush_cancels_locked();
    }
    int rc = tzr_uring_submit_one_locked(sqe);
    tzr_lock_release(&tzr_uring.sq_lock);
    return rc;
}

static int tzr_uring_arm_wake(void) {
    if (tzr_uring.wake_fd < 0) return -1;
    tzr_io_uring_sqe sqe;
    memset(&sqe, 0, sizeof sqe);
    sqe.opcode = TZR_IORING_OP_POLL_ADD;
    sqe.fd = tzr_uring.wake_fd;
    sqe.len = TZR_IORING_POLL_ADD_MULTI;
    sqe.op_flags = (uint32_t)POLLIN;
    sqe.user_data = TZR_URING_UD_WAKE;
    if (tzr_uring_submit_one(&sqe) != 0) return -1;
    atomic_store_explicit(&tzr_uring.wake_armed, 1, memory_order_release);
    return 0;
}

static void tzr_uring_wake(void) {
    if (tzr_uring.wake_fd < 0) return;
    uint64_t one = 1;
    ssize_t n;
    do {
        n = write(tzr_uring.wake_fd, &one, sizeof one);
    } while (n < 0 && errno == EINTR);
}

static uint64_t tzr_uring_key(intptr_t fd, uint32_t seq, int dir) {
    return ((uint64_t)(uint32_t)fd << 32) | ((uint64_t)(seq & 0x7FFFFFFFu) << 1) | (uint64_t)(dir & 1);
}

/* Cancels a registered poll by user_data via IORING_OP_ASYNC_CANCEL (not IORING_OP_POLL_REMOVE):
 * io_poll_remove() fails with -EALREADY without marking IO_POLL_CANCEL_FLAG when a wakeup's
 * task_work is already in flight on the arming M thread, letting multishot POLL_ADD re-arm and
 * pin struct file past close(fd) (G87). IORING_OP_ASYNC_CANCEL sets IO_POLL_CANCEL_FLAG via
 * io_poll_cancel_req() so the in-flight task_work tears down the poll and releases struct file.
 * If submission transiently fails (e.g., EBUSY/EAGAIN), the rolled-back key is queued in
 * cancel_retry and wakes the poller via wake_fd so close, re-arm, and timeout paths never
 * forget an active registration even when the poller is blocked in GETEVENTS. */
static int tzr_uring_cancel_key(uint64_t key) {
    tzr_io_uring_sqe sqe;
    memset(&sqe, 0, sizeof sqe);
    sqe.opcode = TZR_IORING_OP_ASYNC_CANCEL;
    sqe.addr = key;
    sqe.op_flags = 0u;
    sqe.user_data = TZR_URING_UD_IGNORE;
    tzr_lock_acquire(&tzr_uring.sq_lock);
    if (atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_relaxed) > 0u) {
        tzr_uring_flush_cancels_locked();
    }
    int rc = tzr_uring_submit_one_locked(&sqe);
    if (rc != 0 && key != TZR_URING_UD_PROBE) {
        if (tzr_uring.cancel_retry == NULL) {
            tzr_uring.cancel_retry = tzr_uring.cancel_inline;
            tzr_uring.cancel_retry_cap = TZR_URING_CANCEL_INLINE;
        }
        uint32_t n = atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_relaxed);
        if (n == tzr_uring.cancel_retry_cap) {
            uint32_t next_cap = tzr_uring.cancel_retry_cap * 2u;
            uint64_t *grown = NULL;
            if (next_cap > tzr_uring.cancel_retry_cap) {
                if (tzr_uring.cancel_retry == tzr_uring.cancel_inline) {
                    grown = malloc((size_t)next_cap * sizeof(uint64_t));
                    if (grown != NULL) {
                        memcpy(grown, tzr_uring.cancel_inline, (size_t)n * sizeof(uint64_t));
                    }
                } else {
                    grown = realloc(tzr_uring.cancel_retry, (size_t)next_cap * sizeof(uint64_t));
                }
            }
            if (grown == NULL) {
                tzr_lock_release(&tzr_uring.sq_lock);
                tzr_fatal("out of memory");
            }
            tzr_uring.cancel_retry = grown;
            tzr_uring.cancel_retry_cap = next_cap;
        }
        tzr_uring.cancel_retry[n] = key;
        atomic_store_explicit(&tzr_uring.cancel_retry_len, n + 1u, memory_order_release);
    }
    tzr_lock_release(&tzr_uring.sq_lock);
    if (rc != 0 && key != TZR_URING_UD_PROBE) tzr_uring_wake();
    return rc;
}

/* Arms read (dir == 0, permanent multishot when handle != 0) or write (dir == 1, oneshot)
 * independently on io_uring. Without IORING_POLL_ADD_LEVEL, Linux io_poll_parse_events adds
 * EPOLLET so poll completions are edge-triggered, but arming POLLOUT alongside POLLIN on a
 * writable socket still fires an immediate initial POLLOUT completion (and extra wakeups on
 * every send-buffer transition) when no write is waiting. Keeping read's permanent multishot
 * (POLLIN | POLLRDHUP) separate from on-demand oneshot write (POLLOUT) avoids unnecessary
 * POLLOUT completions and gives each direction its own user_data key (bit 0 = dir). */
static int tzr_uring_arm(tzr_pd *pd, intptr_t fd, int dir, int64_t handle) {
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    if (reg != 0 && pd->registered_handle != handle) {
        if (reg & 1u) {
            (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[0], 0));
            pd->seq[0] = tzr_next_seq(pd->seq[0]);
        }
        if (reg & 2u) {
            (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[1], 1));
            pd->seq[1] = tzr_next_seq(pd->seq[1]);
        }
        reg = 0;
        atomic_store_explicit(&pd->registered, 0, memory_order_release);
        atomic_store_explicit(&pd->ready[0], 0, memory_order_release);
        atomic_store_explicit(&pd->ready[1], 0, memory_order_release);
    } else if (reg & (uint8_t)(1u << dir)) {
        (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[dir], dir));
        reg = (uint8_t)(reg & (uint8_t)~(1u << dir));
        atomic_store_explicit(&pd->registered, reg, memory_order_release);
    }
    atomic_store_explicit(&pd->ready[dir], 0, memory_order_release);
    uint32_t seq = tzr_next_seq(pd->seq[dir]);
    tzr_io_uring_sqe sqe;
    memset(&sqe, 0, sizeof sqe);
    sqe.opcode = TZR_IORING_OP_POLL_ADD;
    sqe.fd = (int32_t)fd;
    if (dir == 0) {
        sqe.len = handle != 0 ? TZR_IORING_POLL_ADD_MULTI : 0u;
        sqe.op_flags = (uint32_t)(POLLIN | POLLRDHUP);
    } else {
        sqe.len = 0u;
        sqe.op_flags = (uint32_t)POLLOUT;
    }
    sqe.user_data = tzr_uring_key(fd, seq, dir);
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_netpoll_arm_syscalls, 1, memory_order_relaxed);
#endif
    if (tzr_uring_submit_one(&sqe) != 0) {
        pd->seq[dir] = seq;
        return -1;
    }
    pd->seq[dir] = seq;
    atomic_store_explicit(&pd->registered, (uint8_t)(reg | (uint8_t)(1u << dir)), memory_order_release);
    pd->registered_handle = handle;
    return 0;
}

static void tzr_uring_handle_cqe(const tzr_io_uring_cqe *cqe, tzr_g_list *list) {
    if (cqe->user_data == TZR_URING_UD_WAKE) {
        uint64_t drained = 0;
        while (tzr_uring.wake_fd >= 0 && read(tzr_uring.wake_fd, &drained, sizeof drained) > 0) {}
        if ((cqe->flags & TZR_IORING_CQE_F_MORE) == 0u && tzr_uring.wake_fd >= 0) {
            atomic_store_explicit(&tzr_uring.wake_armed, 0, memory_order_release);
            (void)tzr_uring_arm_wake();
        }
        return;
    }
    if (cqe->user_data == TZR_URING_UD_IGNORE || cqe->user_data == TZR_URING_UD_PROBE) return;
    intptr_t fd = (intptr_t)(cqe->user_data >> 32);
    int dir = (int)(cqe->user_data & 1u);
    uint32_t seq = (uint32_t)((cqe->user_data & 0xFFFFFFFFULL) >> 1);
    tzr_pd *pd = tzr_pd_of(fd, 0);
    if (pd == NULL) return;
    tzr_lock_acquire(&pd->lock);
    if (pd->seq[dir] == seq) {
        int more = (cqe->flags & TZR_IORING_CQE_F_MORE) != 0;
        if (!more) {
            uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
            atomic_store_explicit(&pd->registered, (uint8_t)(reg & (uint8_t)~(1u << dir)), memory_order_release);
        }
        if (cqe->res < 0) {
            if (cqe->res != -ECANCELED) tzr_pd_ready(pd, dir, list);
        } else {
            uint32_t mask = (uint32_t)cqe->res;
            uint32_t want = dir == 0 ? (uint32_t)(POLLIN | POLLRDHUP | POLLERR | POLLHUP)
                                     : (uint32_t)(POLLOUT | POLLERR | POLLHUP);
            if (mask & want) tzr_pd_ready(pd, dir, list);
        }
        if (!more && (cqe->res >= 0 || cqe->res == -ECANCELED) && pd->waiter[dir] != NULL) {
            if (tzr_uring_arm(pd, fd, dir, pd->registered_handle) != 0) tzr_pd_wake_close(pd, dir, list);
        }
    }
    tzr_lock_release(&pd->lock);
}

static void tzr_uring_poll(int64_t delay_ns, tzr_g_list *list) {
    int nonblock = delay_ns == 0;
    if (nonblock) {
        uint32_t h = atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire);
        uint32_t t = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
        if (h == t) {
            tzr_uring_flush_cancels();
            return; /* zero-syscall CQ ring check */
        }
        int expected = 0;
        if (!atomic_compare_exchange_strong_explicit(&tzr_netpoll_nonblock_busy, &expected, 1,
                                                     memory_order_acquire, memory_order_relaxed))
            return;
    } else {
        tzr_uring_flush_cancels();
        if (tzr_uring.wake_fd >= 0
            && atomic_load_explicit(&tzr_uring.wake_armed, memory_order_acquire) == 0) {
            (void)tzr_uring_arm_wake();
        }
        uint32_t h = atomic_load_explicit(tzr_uring.cq_head, memory_order_acquire);
        uint32_t t = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
        if (h == t) {
            if (atomic_load_explicit(&tzr_uring.cancel_retry_len, memory_order_acquire) > 0u
                || (tzr_uring.wake_fd >= 0
                    && atomic_load_explicit(&tzr_uring.wake_armed, memory_order_acquire) == 0)) {
                tzr_os_yield();
                return;
            }
            (void)syscall(__NR_io_uring_enter, tzr_uring.ring_fd, 0u, 1u,
                          TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);
        }
    }
    tzr_io_uring_cqe batch[TZR_NETPOLL_BATCH];
    int n = 0;
    tzr_lock_acquire(&tzr_uring.cq_lock);
    uint32_t head = atomic_load_explicit(tzr_uring.cq_head, memory_order_relaxed);
    uint32_t tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
    while (head != tail && n < TZR_NETPOLL_BATCH) {
        batch[n++] = tzr_uring.cqes[head & tzr_uring.cq_mask];
        head++;
    }
    if (n > 0) atomic_store_explicit(tzr_uring.cq_head, head, memory_order_release);
    tzr_lock_release(&tzr_uring.cq_lock);
    if (nonblock) atomic_store_explicit(&tzr_netpoll_nonblock_busy, 0, memory_order_release);
    tzr_uring_flush_cancels();
    for (int i = 0; i < n; i++) tzr_uring_handle_cqe(&batch[i], list);
}

static int tzr_uring_init(void) {
    tzr_io_uring_params params;
    memset(&params, 0, sizeof params);
    params.flags = TZR_IORING_SETUP_CQSIZE;
    params.cq_entries = 4096;
    int ring_fd = (int)syscall(__NR_io_uring_setup, 256u, &params);
    if (ring_fd < 0) return -1;
    if (fcntl(ring_fd, F_SETFD, FD_CLOEXEC) != 0) {
        close(ring_fd);
        return -1;
    }
    const uint32_t need = TZR_IORING_FEAT_SINGLE_MMAP | TZR_IORING_FEAT_NODROP;
    if ((params.features & need) != need || params.sq_entries == 0 || params.cq_entries == 0) {
        close(ring_fd);
        return -1;
    }
    size_t sring_sz = (size_t)params.sq_off.array + (size_t)params.sq_entries * sizeof(uint32_t);
    size_t cring_sz = (size_t)params.cq_off.cqes + (size_t)params.cq_entries * sizeof(tzr_io_uring_cqe);
    size_t ring_sz = sring_sz > cring_sz ? sring_sz : cring_sz;
    void *ring_ptr = mmap(NULL, ring_sz, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_POPULATE,
                          ring_fd, (off_t)TZR_IORING_OFF_SQ_RING);
    if (ring_ptr == MAP_FAILED) {
        close(ring_fd);
        return -1;
    }
    size_t sqes_sz = (size_t)params.sq_entries * sizeof(tzr_io_uring_sqe);
    void *sqes_ptr = mmap(NULL, sqes_sz, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_POPULATE,
                          ring_fd, (off_t)TZR_IORING_OFF_SQES);
    if (sqes_ptr == MAP_FAILED) {
        munmap(ring_ptr, ring_sz);
        close(ring_fd);
        return -1;
    }
    char *base = ring_ptr;
    tzr_uring.ring_fd = ring_fd;
    tzr_uring.ring_ptr = ring_ptr;
    tzr_uring.ring_sz = ring_sz;
    tzr_uring.sqes = sqes_ptr;
    tzr_uring.sqes_sz = sqes_sz;
    tzr_uring.sq_head = (_Atomic uint32_t *)(void *)(base + params.sq_off.head);
    tzr_uring.sq_tail = (_Atomic uint32_t *)(void *)(base + params.sq_off.tail);
    tzr_uring.sq_mask = *(uint32_t *)(void *)(base + params.sq_off.ring_mask);
    tzr_uring.sq_entries = params.sq_entries;
    tzr_uring.sq_array = (uint32_t *)(void *)(base + params.sq_off.array);
    tzr_uring.cq_head = (_Atomic uint32_t *)(void *)(base + params.cq_off.head);
    tzr_uring.cq_tail = (_Atomic uint32_t *)(void *)(base + params.cq_off.tail);
    tzr_uring.cq_mask = *(uint32_t *)(void *)(base + params.cq_off.ring_mask);
    tzr_uring.cqes = (tzr_io_uring_cqe *)(void *)(base + params.cq_off.cqes);
    if (tzr_uring.cancel_retry != NULL && tzr_uring.cancel_retry != tzr_uring.cancel_inline) {
        free(tzr_uring.cancel_retry);
    }
    tzr_uring.cancel_retry = tzr_uring.cancel_inline;
    tzr_uring.cancel_retry_cap = TZR_URING_CANCEL_INLINE;
    atomic_store_explicit(&tzr_uring.cancel_retry_len, 0u, memory_order_relaxed);
    atomic_store_explicit(&tzr_uring.wake_armed, 0, memory_order_relaxed);

    /* Probe IORING_POLL_ADD_MULTI support (Linux 5.13+): kernels without multishot poll fall back
     * transparently to permanent edge-triggered epoll. */
    int efd = eventfd(1, EFD_NONBLOCK | EFD_CLOEXEC);
    if (efd < 0) goto fail;
    tzr_io_uring_sqe probe;
    memset(&probe, 0, sizeof probe);
    probe.opcode = TZR_IORING_OP_POLL_ADD;
    probe.fd = efd;
    probe.len = TZR_IORING_POLL_ADD_MULTI;
    probe.op_flags = (uint32_t)POLLIN;
    probe.user_data = TZR_URING_UD_PROBE;
    if (tzr_uring_submit_one(&probe) != 0) {
        close(efd);
        goto fail;
    }
    long got;
    do {
        got = syscall(__NR_io_uring_enter, ring_fd, 0u, 1u, TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);
    } while (got < 0 && errno == EINTR);
    int multi_ok = 0;
    uint32_t head = atomic_load_explicit(tzr_uring.cq_head, memory_order_relaxed);
    uint32_t tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
    while (head != tail) {
        tzr_io_uring_cqe cqe = tzr_uring.cqes[head & tzr_uring.cq_mask];
        head++;
        if (cqe.user_data == TZR_URING_UD_PROBE && cqe.res >= 0 && (cqe.flags & TZR_IORING_CQE_F_MORE) != 0)
            multi_ok = 1;
    }
    atomic_store_explicit(tzr_uring.cq_head, head, memory_order_release);
    if (multi_ok) {
        if (tzr_uring_cancel_key(TZR_URING_UD_PROBE) != 0) {
            close(efd);
            goto fail;
        }
        int saw_cancel = 0;
        int saw_probe_end = 0;
        int cancel_missing = 0;
        while (!saw_cancel || (!saw_probe_end && !cancel_missing)) {
            head = atomic_load_explicit(tzr_uring.cq_head, memory_order_relaxed);
            tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
            if (head == tail) {
                do {
                    got = syscall(__NR_io_uring_enter, ring_fd, 0u, 1u,
                                  TZR_IORING_ENTER_GETEVENTS, (void *)NULL, (size_t)0);
                } while (got < 0 && errno == EINTR);
                if (got < 0) break;
                tail = atomic_load_explicit(tzr_uring.cq_tail, memory_order_acquire);
            }
            while (head != tail) {
                tzr_io_uring_cqe cqe = tzr_uring.cqes[head & tzr_uring.cq_mask];
                head++;
                if (cqe.user_data == TZR_URING_UD_IGNORE) {
                    saw_cancel = 1;
                    if (cqe.res == -ENOENT) cancel_missing = 1;
                } else if (cqe.user_data == TZR_URING_UD_PROBE
                           && (cqe.flags & TZR_IORING_CQE_F_MORE) == 0u) {
                    saw_probe_end = 1;
                }
            }
            atomic_store_explicit(tzr_uring.cq_head, head, memory_order_release);
        }
        if (!saw_cancel || (!saw_probe_end && !cancel_missing)) {
            close(efd);
            goto fail;
        }
    }
    close(efd);
    if (!multi_ok) goto fail;
    int wake_fd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    if (wake_fd < 0) goto fail;
    tzr_uring.wake_fd = wake_fd;
    if (tzr_uring_arm_wake() != 0) goto fail;
    return 0;

fail:
    atomic_store_explicit(&tzr_uring.wake_armed, 0, memory_order_relaxed);
    if (tzr_uring.wake_fd >= 0) {
        close(tzr_uring.wake_fd);
        tzr_uring.wake_fd = -1;
    }
    munmap(sqes_ptr, sqes_sz);
    munmap(ring_ptr, ring_sz);
    close(ring_fd);
    tzr_uring.ring_fd = -1;
    tzr_uring.ring_ptr = NULL;
    tzr_uring.sqes = NULL;
    return -1;
}

static int tzr_pd_is_armed(const tzr_pd *pd, int dir, int64_t handle) {
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    if (tzr_linux_use_uring) {
        return handle != 0 && pd->registered_handle == handle && (reg & (uint8_t)(1u << dir)) != 0;
    }
    (void)dir;
    return handle != 0 && pd->registered_handle == handle && reg != 0;
}

/* Registers permanent edge-triggered interest on io_uring (multishot) or epoll (pd->lock held). */
static int tzr_netpoll_arm(tzr_pd *pd, intptr_t fd, int dir, int64_t handle) {
    if (tzr_linux_use_uring) return tzr_uring_arm(pd, fd, dir, handle);
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    if (handle != 0 && pd->registered_handle != handle) {
        atomic_store_explicit(&pd->ready[0], 0, memory_order_release);
        atomic_store_explicit(&pd->ready[1], 0, memory_order_release);
    } else if (handle == 0) {
        atomic_store_explicit(&pd->ready[dir], 0, memory_order_release);
        if (!reg) atomic_store_explicit(&pd->ready[1 - dir], 0, memory_order_release);
    }
    struct epoll_event event;
    uint32_t seq = tzr_next_seq(pd->seq[0]);
    event.events = EPOLLIN | EPOLLOUT | EPOLLET | EPOLLRDHUP;
    event.data.u64 = tzr_pd_key(fd, seq);
    int op = reg ? EPOLL_CTL_MOD : EPOLL_CTL_ADD;
#if defined(TZR_TEST_INTROSPECTION)
    atomic_fetch_add_explicit(&tzr_netpoll_arm_syscalls, 1, memory_order_relaxed);
#endif
    if (epoll_ctl(tzr_netpoll_fd, op, (int)fd, &event) != 0) {
        if (errno != (op == EPOLL_CTL_MOD ? ENOENT : EEXIST)) return -1;
        op = op == EPOLL_CTL_MOD ? EPOLL_CTL_ADD : EPOLL_CTL_MOD;
        if (epoll_ctl(tzr_netpoll_fd, op, (int)fd, &event) != 0) return -1;
    }
    pd->seq[0] = seq;
    atomic_store_explicit(&pd->registered, 1, memory_order_release);
    pd->registered_handle = handle;
    return 0;
}

static void tzr_netpoll_delete(tzr_pd *pd, intptr_t fd) {
    uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
    if (!reg) return;
    if (tzr_linux_use_uring) {
        if (reg & 1u) (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[0], 0));
        if (reg & 2u) (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[1], 1));
        return;
    }
    (void)epoll_ctl(tzr_netpoll_fd, EPOLL_CTL_DEL, (int)fd, NULL);
}

static void tzr_netpoll(int64_t delay_ns, tzr_g_list *list) {
    if (tzr_linux_use_uring) {
        tzr_uring_poll(delay_ns, list);
        return;
    }
    int nonblock = delay_ns == 0;
    if (nonblock) {
        int expected = 0;
        if (!atomic_compare_exchange_strong_explicit(&tzr_netpoll_nonblock_busy, &expected, 1,
                                                     memory_order_acquire, memory_order_relaxed))
            return;
    }
    struct epoll_event events[TZR_NETPOLL_BATCH];
    int n = epoll_wait(tzr_netpoll_fd, events, TZR_NETPOLL_BATCH, nonblock ? 0 : -1);
    if (nonblock) atomic_store_explicit(&tzr_netpoll_nonblock_busy, 0, memory_order_release);
    for (int i = 0; i < n; i++) {
        uint64_t key = events[i].data.u64;
        uint32_t ready = events[i].events;
        tzr_pd *pd = tzr_pd_of((intptr_t)(key >> 32), 0);
        if (pd == NULL) continue;
        tzr_lock_acquire(&pd->lock);
        if (pd->seq[0] == (uint32_t)key) {
            if (ready & (EPOLLIN | EPOLLRDHUP | EPOLLERR | EPOLLHUP)) tzr_pd_ready(pd, 0, list);
            if (ready & (EPOLLOUT | EPOLLERR | EPOLLHUP)) tzr_pd_ready(pd, 1, list);
        }
        tzr_lock_release(&pd->lock);
    }
}

static int tzr_netpoll_open(void) {
    const char *pref = getenv("TSUZURI_NETPOLL");
    if ((pref == NULL || strcmp(pref, "epoll") != 0) && tzr_uring_init() == 0) {
        tzr_linux_use_uring = 1;
        return tzr_uring.ring_fd;
    }
    tzr_linux_use_uring = 0;
    return epoll_create1(EPOLL_CLOEXEC);
}
#if defined(TZR_TEST_INTROSPECTION)
static __attribute__((unused)) const char *tzr_netpoll_backend_name(void) { return tzr_linux_use_uring ? "io_uring" : "epoll"; }
#endif
#endif

static void *tzr_netpoller(void *arg) {
    (void)arg;
    for (;;) {
        tzr_g_list ready = {0};
        tzr_netpoll(-1, &ready);
        if (ready.head != NULL) tzr_injectglist(&ready);
    }
    return NULL;
}

static void tzr_netpoll_init(void) {
    int fd = tzr_netpoll_open();
    if (fd < 0) {
        atomic_store(&tzr_netpoll_state, 2);
        return;
    }
    tzr_netpoll_fd = fd;
    tzr_thread_start(tzr_netpoller, NULL, 256 * 1024, "cannot start the netpoller thread");
    atomic_store_explicit(&tzr_netpoll_state, 1, memory_order_release);
}

/* Waits on a tzroutine until the descriptor can be read (write == 0) or written, or `timeout` ns
 * pass (-1: no limit): 0 ready (an error, a hang-up or a close counts: the next call reports it),
 * 1 timed out, -1 when net.c must poll (a thread, a G inside a blocking call, a second waiter of a
 * kind, or a descriptor that the netpoller cannot take). A `handle` (not 0) that `open` finds closed
 * is ready at once: net.c then reports it. `open` is asked under the descriptor's lock, which net.c's
 * close takes after forgetting the handle, so a wait that starts is woken by a close that follows,
 * and none starts on a descriptor that another socket took after the close. */
static void tzr_netpoll_wake_ctx(void *opaque, int dir, tzr_netwait *w, int outcome, tzr_g_list *list) {
    tzr_pd *pd = opaque;
    tzr_lock_acquire(&pd->lock);
    if (pd->waiter[dir] == w) {
        pd->waiter[dir] = NULL;
        atomic_store_explicit(&pd->waiting[dir], 0, memory_order_release);
        tzr_pd_cancel_timer_locked(pd, dir);
    }
    (void)tzr_netwait_post_collect(w, outcome, list);
    tzr_lock_release(&pd->lock);
}

static int32_t tzr_netpoll_wait_ctx(intptr_t fd, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t),
                                    int64_t handle, void *ctx) {
    tzr_m *m = tzr_this_m();
    tzr_g *curg = NULL;
    tzr_p *owner_p = NULL;
    if (m != NULL) {
        if (m->curg == NULL || m->syscall_depth > 0 || (timeout >= 0 && m->p == NULL)) return -1;
        curg = m->curg;
        owner_p = m->p;
    } else if (ctx != NULL && timeout < 0) {
        curg = tzr_current();
    } else {
        return -1;
    }
    if (atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) == 0)
        tzr_run_once(&tzr_netpoll_once, tzr_netpoll_init);
    if (atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) != 1) return -1;
    tzr_pd *pd = tzr_pd_of(fd, 1);
    if (pd == NULL) return -1;
    int dir = write != 0;
    tzr_netwait w = {.g = curg, .state = TZR_NW_ARMED};
    uint64_t tseq = 0;
    tzr_lock_acquire(&pd->lock);
    if (pd->waiter[dir] != NULL) {
        tzr_lock_release(&pd->lock);
        return -1;
    }
    if (handle != 0 && !open(handle, fd)) {
        tzr_lock_release(&pd->lock);
        return 0; /* ready: net.c sees the closed handle */
    }
    if (tzr_pd_is_armed(pd, dir, handle)) {
        int ready = atomic_load_explicit(&pd->ready[dir], memory_order_relaxed);
        if (!ready && atomic_load_explicit(&pd->taker_id[dir], memory_order_relaxed) != curg->id) {
            /* Clear taker_id before poll so a concurrent Linux UDP recvmsg sees a non-matching
             * taker_id if it finishes after this poll starts (orders with tzr_netpoll_dgram_read). */
            atomic_store_explicit(&pd->taker_id[dir], 0, memory_order_seq_cst);
            struct pollfd look = {.fd = (int)fd, .events = dir ? POLLOUT : POLLIN};
            ready = poll(&look, 1, 0) != 0;
        }
        if (ready) {
            atomic_store_explicit(&pd->ready[dir], 0, memory_order_release);
            atomic_store_explicit(&pd->taker_id[dir], curg->id, memory_order_release);
            tzr_lock_release(&pd->lock);
            return 0;
        }
    } else if (tzr_netpoll_arm(pd, fd, dir, handle) != 0) {
        tzr_lock_release(&pd->lock);
        return -1;
    }
    pd->waiter[dir] = &w;
    atomic_store_explicit(&pd->waiting[dir], 1, memory_order_seq_cst);
    if (timeout >= 0) {
        tseq = (atomic_load_explicit(&pd->timer_seq[dir], memory_order_relaxed) + 1u) | 1u;
        atomic_store_explicit(&pd->timer_seq[dir], tseq, memory_order_release);
        pd->timer_p[dir] = owner_p;
    }
    tzr_lock_release(&pd->lock);

    tzr_ctx_netwait cw;
    if (ctx != NULL) {
        int why = tzr_ctx_register_netwait(ctx, &cw, pd, dir, &w);
        if (why != 0) {
            tzr_lock_acquire(&pd->lock);
            if (pd->waiter[dir] == &w) {
                pd->waiter[dir] = NULL;
                atomic_store_explicit(&pd->waiting[dir], 0, memory_order_release);
                tzr_pd_cancel_timer_locked(pd, dir);
            } else if (atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_READY) {
                atomic_store_explicit(&pd->ready[dir], 1, memory_order_release);
            }
#if defined(__linux__)
            uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
            if (handle == 0 && tzr_linux_use_uring && (reg & (uint8_t)(1u << dir)) != 0
                && pd->registered_handle == 0 && pd->waiter[dir] == NULL) {
                (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[dir], dir));
                pd->seq[dir] = tzr_next_seq(pd->seq[dir]);
                atomic_store_explicit(&pd->registered, (uint8_t)(reg & (uint8_t)~(1u << dir)), memory_order_release);
            }
#endif
            tzr_lock_release(&pd->lock);
            return why == 1 ? 2 : 1;
        }
    }

    atomic_fetch_add(&tzr_sched.nnetwait, 1);
    if (timeout >= 0 && atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_ARMED) {
        int64_t when = tzr_deadline(tzr_nanotime(), timeout);
        tzr_ptimer_push(owner_p, when, pd, tseq, dir);
    }
    if (atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_ARMED) {
        tzr_park(tzr_netwait_commit, &w, "Net wait");
    }
    atomic_fetch_sub(&tzr_sched.nnetwait, 1);
    if (ctx != NULL) tzr_ctx_unregister_netwait(ctx, &cw);
    int settled = atomic_load_explicit(&w.state, memory_order_acquire);
    int outcome = settled == TZR_NW_CANCELED ? 2 : (settled == TZR_NW_TIMEDOUT ? 1 : 0);
#if defined(__linux__)
    /* On io_uring with handle == 0 (connect or direct tests without tzr_netpoll_close), cancel an
     * expired or cancelled oneshot POLL_ADD promptly so its kernel file reference drops before close(fd). */
    if (outcome != 0 && handle == 0 && tzr_linux_use_uring) {
        tzr_lock_acquire(&pd->lock);
        uint8_t reg = atomic_load_explicit(&pd->registered, memory_order_relaxed);
        if ((reg & (uint8_t)(1u << dir)) != 0 && pd->registered_handle == 0 && pd->waiter[dir] == NULL) {
            (void)tzr_uring_cancel_key(tzr_uring_key(fd, pd->seq[dir], dir));
            pd->seq[dir] = tzr_next_seq(pd->seq[dir]);
            atomic_store_explicit(&pd->registered, (uint8_t)(reg & (uint8_t)~(1u << dir)), memory_order_release);
        }
        tzr_lock_release(&pd->lock);
    }
#endif
    return outcome;
}

static int32_t tzr_netpoll_wait(intptr_t fd, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t),
                                int64_t handle) {
    return tzr_netpoll_wait_ctx(fd, write, timeout, open, handle, NULL);
}

/* A socket that net.c is about to close, after it forgot its handle: removes permanent kernel
 * interest, advances generations so late in-flight events are ignored, and batch-wakes waiters. */
static void tzr_netpoll_close(intptr_t fd) {
    tzr_pd *pd = tzr_pd_of(fd, 0);
    if (pd == NULL) return;
    tzr_g_list ready = {0};
    tzr_lock_acquire(&pd->lock);
    tzr_netpoll_delete(pd, fd);
    pd->seq[0] = tzr_next_seq(pd->seq[0]);
    pd->seq[1] = tzr_next_seq(pd->seq[1]);
    atomic_store_explicit(&pd->registered, 0, memory_order_release);
    pd->registered_handle = 0;
    atomic_store_explicit(&pd->ready[0], 0, memory_order_release);
    atomic_store_explicit(&pd->ready[1], 0, memory_order_release);
    atomic_store_explicit(&pd->taker_id[0], 0, memory_order_release);
    atomic_store_explicit(&pd->taker_id[1], 0, memory_order_release);
    tzr_pd_wake_close(pd, 0, &ready);
    tzr_pd_wake_close(pd, 1, &ready);
    tzr_lock_release(&pd->lock);
    if (ready.head != NULL) tzr_injectglist(&ready);
}

#if defined(__linux__)
/* Linux UDP splits sk_receive_queue and reader_queue: on weakly-ordered architectures (ARM64),
 * udp_poll()'s lockless checks can race with recvmsg()'s skb_queue_splice_tail_init() and return
 * 0 while another datagram stays in reader_queue, dropping the EPOLLET / io_uring POLL_ADD_MULTI
 * wakeup. Re-checking once on the reading thread (after its own splice) on a shared armed socket
 * preserves readiness without adding syscalls to single-reader sockets. */
static void tzr_netpoll_dgram_read(intptr_t fd) {
    if (atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) != 1) return;
    tzr_pd *pd = tzr_pd_of(fd, 0);
    if (pd == NULL) return;
    if (atomic_load_explicit(&pd->registered, memory_order_acquire) == 0) return;
    tzr_m *m = tzr_this_m();
    uint64_t curg_id = (m != NULL && m->curg != NULL) ? m->curg->id : 0;
    if (atomic_load_explicit(&pd->waiting[0], memory_order_seq_cst) == 0
        && (atomic_load_explicit(&pd->ready[0], memory_order_acquire) != 0
            || (curg_id != 0
                && atomic_load_explicit(&pd->taker_id[0], memory_order_seq_cst) == curg_id))) {
        return;
    }
    tzr_g_list ready = {0};
    tzr_lock_acquire(&pd->lock);
    if (atomic_load_explicit(&pd->registered, memory_order_relaxed) != 0
        && (pd->waiter[0] != NULL
            || atomic_load_explicit(&pd->ready[0], memory_order_relaxed) == 0)) {
        struct pollfd look = {.fd = (int)fd, .events = POLLIN};
        if (poll(&look, 1, 0) != 0) tzr_pd_ready(pd, 0, &ready);
    }
    tzr_lock_release(&pd->lock);
    if (ready.head != NULL) tzr_injectglist(&ready);
}
#endif
#elif defined(TZ_NET_WINSOCK)
/* PR21 Phase 1: native Windows IOCP netpoller over \Device\Afd\Tsuzuri (IOCTL_AFD_POLL) +
 * GetQueuedCompletionStatusEx. Replaces the O(N) WSAPoll array and loopback UDP kick with O(1)
 * kernel completion notifications, sharded socket-to-descriptor lookup, immortal slab-pooled
 * tzr_win_pd records (never freed; recycled only after the in-flight IRP completes), per-P 4-ary
 * socket deadline timers, batch wakeups (tzr_injectglist), and non-blocking tzr_netpoll(0) in
 * tzr_findrunnable. Handles TCP listen/accept, connect (+ connect failure), read/write, and UDP
 * recvfrom/sendto uniformly with zero extra linker dependencies. */
#define TZR_NETPOLL_BATCH 128
#define TZR_WIN_BUCKETS 64u
#define TZR_WIN_POOL_CHUNK 64u
#define TZR_IOCP_KEY_AFD ((ULONG_PTR)1)
#define TZR_IOCP_KEY_WAKE ((ULONG_PTR)2)

#define TZR_AFD_READ_EVENTS \
    (TZR_AFD_POLL_RECEIVE | TZR_AFD_POLL_ACCEPT | TZR_AFD_POLL_DISCONNECT | TZR_AFD_POLL_ABORT | TZR_AFD_POLL_LOCAL_CLOSE)
#define TZR_AFD_WRITE_EVENTS \
    (TZR_AFD_POLL_SEND | TZR_AFD_POLL_CONNECT | TZR_AFD_POLL_CONNECT_FAIL | TZR_AFD_POLL_ABORT | TZR_AFD_POLL_LOCAL_CLOSE)

typedef struct tzr_win_pd {
    tzr_lock lock;
    SOCKET sock;
    HANDLE base_sock;
    int64_t registered_handle;
    int closed;
    int poll_inflight;
    int poll_cancelling;
    ULONG armed_events;
    tzr_netwait *waiter[2];
    _Atomic uint64_t timer_seq[2]; /* monotonic across reuse; 0 and UINT64_MAX reserved */
    _Atomic uint64_t timer_active[2]; /* 0 = none, single waiter's seq, UINT64_MAX = >=2 timed waiters */
    tzr_io_status_block iosb;
    tzr_afd_poll_info poll_info;
    struct tzr_win_pd *hash_next;
    struct tzr_win_pd *free_next;
} tzr_win_pd;

typedef struct {
    tzr_lock lock;
    tzr_win_pd *head;
} tzr_win_bucket;

static tzr_win_bucket tzr_win_buckets[TZR_WIN_BUCKETS];
static tzr_lock tzr_win_pool_lock;
static tzr_win_pd *tzr_win_pd_free;
static tzr_nt_afd_api tzr_win_afd_api;
static HANDLE tzr_win_iocp;
static HANDLE tzr_win_afd;

static tzr_once tzr_netpoll_once = TZR_ONCE_INIT;
static _Atomic int tzr_netpoll_state; /* 0 not started, 1 running, 2 cannot start (net.c polls) */
static _Atomic int tzr_netpoll_nonblock_busy;

#if defined(TZR_TEST_INTROSPECTION)
static __attribute__((unused)) const char *tzr_netpoll_backend_name(void) { return "iocp"; }
#endif

static int tzr_netpoll_should_poll(void) {
    return atomic_load_explicit(&tzr_sched.nnetwait, memory_order_relaxed) > 0
           && atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) == 1;
}

static size_t tzr_win_bucket_index(SOCKET sock) {
    uintptr_t h = (uintptr_t)sock;
    return (size_t)(((h >> 2) ^ (h >> 10)) & (TZR_WIN_BUCKETS - 1u));
}

/* Allocates an immortal tzr_win_pd from the slab pool (preserving monotonic timer_seq across reuse). */
static tzr_win_pd *tzr_win_pd_alloc(SOCKET sock) {
    tzr_lock_acquire(&tzr_win_pool_lock);
    tzr_win_pd *pd = tzr_win_pd_free;
    if (pd != NULL) {
        tzr_win_pd_free = pd->free_next;
    } else {
        tzr_win_pd *chunk = calloc(TZR_WIN_POOL_CHUNK, sizeof *chunk);
        if (chunk != NULL) {
            pd = &chunk[0];
            for (size_t i = 1; i < TZR_WIN_POOL_CHUNK; i++) {
                chunk[i].free_next = tzr_win_pd_free;
                tzr_win_pd_free = &chunk[i];
            }
        }
    }
    tzr_lock_release(&tzr_win_pool_lock);
    if (pd == NULL) return NULL;
    pd->sock = sock;
    pd->base_sock = NULL;
    pd->registered_handle = 0;
    pd->closed = 0;
    pd->poll_inflight = 0;
    pd->poll_cancelling = 0;
    pd->armed_events = 0;
    pd->waiter[0] = NULL;
    pd->waiter[1] = NULL;
    atomic_store_explicit(&pd->timer_active[0], 0, memory_order_relaxed);
    atomic_store_explicit(&pd->timer_active[1], 0, memory_order_relaxed);
    pd->hash_next = NULL;
    pd->free_next = NULL;
    return pd;
}

static void tzr_win_pd_recycle(tzr_win_pd *pd) {
    tzr_lock_acquire(&tzr_win_pool_lock);
    pd->free_next = tzr_win_pd_free;
    tzr_win_pd_free = pd;
    tzr_lock_release(&tzr_win_pool_lock);
}

static void tzr_win_pd_sync_timer_active_locked(tzr_win_pd *pd, int dir) {
    uint64_t active = 0;
    for (tzr_netwait *cur = pd->waiter[dir]; cur != NULL; cur = cur->next) {
        if (cur->timer_seq == 0) continue;
        if (active == 0) active = cur->timer_seq;
        else { active = UINT64_MAX; break; }
    }
    atomic_store_explicit(&pd->timer_active[dir], active, memory_order_release);
}

static int tzr_win_pd_unlink_locked(tzr_win_pd *pd, int dir, tzr_netwait *target) {
    for (tzr_netwait **link = &pd->waiter[dir]; *link != NULL; link = &(*link)->next) {
        if (*link == target) {
            *link = target->next;
            target->next = NULL;
            if (target->timer_seq != 0) {
                target->timer_seq = 0;
                if (target->timer_p != NULL) {
                    atomic_fetch_add_explicit(&target->timer_p->net_timers_deleted, 1, memory_order_relaxed);
                    target->timer_p = NULL;
                }
                tzr_win_pd_sync_timer_active_locked(pd, dir);
            }
            return 1;
        }
    }
    return 0;
}

static int tzr_pd_timer_alive(void *opaque, int dir, uint64_t seq) {
    tzr_win_pd *pd = opaque;
    uint64_t active = atomic_load_explicit(&pd->timer_active[dir], memory_order_acquire);
    return active != 0 && (active == seq || active == UINT64_MAX);
}

static void tzr_pd_expire(void *opaque, int dir, uint64_t seq, tzr_g_list *list) {
    tzr_win_pd *pd = opaque;
    tzr_lock_acquire(&pd->lock);
    for (tzr_netwait **link = &pd->waiter[dir]; *link != NULL; link = &(*link)->next) {
        tzr_netwait *w = *link;
        if (w->timer_seq == seq) {
            *link = w->next;
            w->next = NULL;
            w->timer_seq = 0;
            w->timer_p = NULL;
            tzr_win_pd_sync_timer_active_locked(pd, dir);
            (void)tzr_netwait_post_collect(w, TZR_NW_TIMEDOUT, list);
            break;
        }
    }
    tzr_lock_release(&pd->lock);
}

static void tzr_win_pd_wake(tzr_win_pd *pd, int dir, tzr_g_list *list) {
    tzr_netwait *w = pd->waiter[dir];
    if (w == NULL) return;
    pd->waiter[dir] = NULL;
    atomic_store_explicit(&pd->timer_active[dir], 0, memory_order_release);
    while (w != NULL) {
        tzr_netwait *next = w->next;
        w->next = NULL;
        if (w->timer_seq != 0) {
            w->timer_seq = 0;
            if (w->timer_p != NULL) {
                atomic_fetch_add_explicit(&w->timer_p->net_timers_deleted, 1, memory_order_relaxed);
                w->timer_p = NULL;
            }
        }
        (void)tzr_netwait_post_collect(w, TZR_NW_READY, list);
        w = next;
    }
}

/* Submits an async IOCTL_AFD_POLL IRP on tzr_win_afd for pd (pd->lock held, poll_inflight == 0). */
static int tzr_win_afd_submit(tzr_win_pd *pd, ULONG events) {
    if (pd->base_sock == NULL) return -1;
    ZeroMemory(&pd->iosb, sizeof pd->iosb);
    ZeroMemory(&pd->poll_info, sizeof pd->poll_info);
    pd->poll_info.Timeout.QuadPart = INT64_MAX;
    pd->poll_info.NumberOfHandles = 1;
    pd->poll_info.Exclusive = 0;
    pd->poll_info.Handles[0].Handle = pd->base_sock;
    pd->poll_info.Handles[0].Events = events;
    pd->poll_info.Handles[0].Status = 0;
    tzr_ntstatus st = tzr_win_afd_api.device_io_control(
        tzr_win_afd,
        NULL,
        NULL,
        pd,
        &pd->iosb,
        TZR_IOCTL_AFD_POLL,
        &pd->poll_info,
        (ULONG)sizeof pd->poll_info,
        &pd->poll_info,
        (ULONG)sizeof pd->poll_info);
    if (!TZR_NT_SUCCESS(st)) return -1;
    /* Without FILE_SKIP_COMPLETION_PORT_ON_SUCCESS, both STATUS_SUCCESS and STATUS_PENDING deliver
     * a completion packet to tzr_win_iocp carrying ApcContext == pd. */
    pd->poll_inflight = 1;
    pd->poll_cancelling = 0;
    pd->armed_events = events;
    return 0;
}

static void tzr_win_afd_cancel_locked(tzr_win_pd *pd) {
    if (!pd->poll_inflight || pd->poll_cancelling) return;
    pd->poll_cancelling = 1;
    tzr_io_status_block cancel_iosb;
    ZeroMemory(&cancel_iosb, sizeof cancel_iosb);
    (void)tzr_win_afd_api.cancel_io_ex(tzr_win_afd, &pd->iosb, &cancel_iosb);
}

static void tzr_win_iocp_complete(tzr_win_pd *pd, tzr_g_list *list) {
    int recycle = 0;
    int detach_local_close = 0;
    SOCKET close_sock = INVALID_SOCKET;
    tzr_lock_acquire(&pd->lock);
    pd->poll_inflight = 0;
    pd->poll_cancelling = 0;
    pd->armed_events = 0;
    if (pd->closed) {
        recycle = 1;
    } else {
        tzr_ntstatus status = pd->iosb.Status;
        ULONG revents = pd->poll_info.NumberOfHandles > 0 ? pd->poll_info.Handles[0].Events : 0;
        if (status != TZR_STATUS_CANCELLED) {
            int err = !TZR_NT_SUCCESS(status)
                      || (revents & (TZR_AFD_POLL_ABORT | TZR_AFD_POLL_LOCAL_CLOSE)) != 0;
            if (err || (revents & (TZR_AFD_POLL_RECEIVE | TZR_AFD_POLL_ACCEPT | TZR_AFD_POLL_DISCONNECT)) != 0)
                tzr_win_pd_wake(pd, 0, list);
            if (err || (revents & (TZR_AFD_POLL_SEND | TZR_AFD_POLL_CONNECT | TZR_AFD_POLL_CONNECT_FAIL)) != 0)
                tzr_win_pd_wake(pd, 1, list);
        }
        if (pd->waiter[0] != NULL || pd->waiter[1] != NULL) {
            ULONG want = 0;
            if (pd->waiter[0] != NULL) want |= TZR_AFD_READ_EVENTS;
            if (pd->waiter[1] != NULL) want |= TZR_AFD_WRITE_EVENTS;
            if (tzr_win_afd_submit(pd, want) != 0) {
                tzr_win_pd_wake(pd, 0, list);
                tzr_win_pd_wake(pd, 1, list);
            }
        } else if ((revents & TZR_AFD_POLL_LOCAL_CLOSE) != 0) {
            detach_local_close = 1;
            close_sock = pd->sock;
        }
    }
    tzr_lock_release(&pd->lock);
    if (recycle) {
        tzr_win_pd_recycle(pd);
        return;
    }
    if (detach_local_close) {
        tzr_win_bucket *b = &tzr_win_buckets[tzr_win_bucket_index(close_sock)];
        tzr_lock_acquire(&b->lock);
        for (tzr_win_pd **link = &b->head; *link != NULL; link = &(*link)->hash_next) {
            if (*link == pd) {
                tzr_lock_acquire(&pd->lock);
                if (!pd->closed && !pd->poll_inflight && pd->waiter[0] == NULL && pd->waiter[1] == NULL) {
                    *link = pd->hash_next;
                    pd->hash_next = NULL;
                    pd->closed = 1;
                    recycle = 1;
                }
                tzr_lock_release(&pd->lock);
                break;
            }
        }
        tzr_lock_release(&b->lock);
        if (recycle) tzr_win_pd_recycle(pd);
    }
}

static void tzr_netpoll(int64_t delay_ns, tzr_g_list *list) {
    int nonblock = delay_ns == 0;
    if (nonblock) {
        int expected = 0;
        if (!atomic_compare_exchange_strong_explicit(&tzr_netpoll_nonblock_busy, &expected, 1,
                                                     memory_order_acquire, memory_order_relaxed))
            return;
    }
    OVERLAPPED_ENTRY entries[TZR_NETPOLL_BATCH];
    ULONG count = 0;
    BOOL ok = GetQueuedCompletionStatusEx(tzr_win_iocp, entries, TZR_NETPOLL_BATCH, &count,
                                          nonblock ? 0 : INFINITE, FALSE);
    if (nonblock) atomic_store_explicit(&tzr_netpoll_nonblock_busy, 0, memory_order_release);
    if (!ok) return;
    for (ULONG i = 0; i < count; i++) {
        if (entries[i].lpCompletionKey == TZR_IOCP_KEY_AFD && entries[i].lpOverlapped != NULL) {
            tzr_win_iocp_complete((tzr_win_pd *)entries[i].lpOverlapped, list);
        }
    }
}

static void *tzr_netpoller(void *arg) {
    (void)arg;
    for (;;) {
        tzr_g_list ready = {0};
        tzr_netpoll(-1, &ready);
        if (ready.head != NULL) tzr_injectglist(&ready);
    }
    return NULL;
}

static void tzr_netpoll_init(void) {
    if (!tzr_nt_afd_load(&tzr_win_afd_api)) {
        atomic_store_explicit(&tzr_netpoll_state, 2, memory_order_release);
        return;
    }
    HANDLE iocp = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    if (iocp == NULL) {
        atomic_store_explicit(&tzr_netpoll_state, 2, memory_order_release);
        return;
    }
    HANDLE afd = tzr_win_afd_open(&tzr_win_afd_api);
    if (afd == NULL || CreateIoCompletionPort(afd, iocp, TZR_IOCP_KEY_AFD, 0) != iocp) {
        if (afd != NULL) CloseHandle(afd);
        CloseHandle(iocp);
        atomic_store_explicit(&tzr_netpoll_state, 2, memory_order_release);
        return;
    }
    tzr_win_iocp = iocp;
    tzr_win_afd = afd;
    tzr_thread_start(tzr_netpoller, NULL, 256 * 1024, "cannot start the netpoller thread");
    atomic_store_explicit(&tzr_netpoll_state, 1, memory_order_release);
}

static void tzr_netpoll_wake_ctx(void *opaque, int dir, tzr_netwait *w, int outcome, tzr_g_list *list) {
    tzr_win_pd *pd = opaque;
    tzr_lock_acquire(&pd->lock);
    (void)tzr_win_pd_unlink_locked(pd, dir, w);
    (void)tzr_netwait_post_collect(w, outcome, list);
    tzr_lock_release(&pd->lock);
}

/* Waits on a tzroutine (or host pseudo-G when `ctx != NULL`) for socket readiness via Windows IOCP +
 * IOCTL_AFD_POLL. `open` is checked under the socket's shard bucket lock, synchronized with tzr_netpoll_close (TZ08). */
static int32_t tzr_netpoll_wait_ctx(intptr_t fd, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t),
                                    int64_t handle, void *ctx) {
    tzr_m *m = tzr_this_m();
    tzr_g *curg = NULL;
    tzr_p *owner_p = NULL;
    if (m != NULL) {
        if (m->curg == NULL || m->syscall_depth > 0 || (timeout >= 0 && m->p == NULL)) return -1;
        curg = m->curg;
        owner_p = m->p;
    } else if (ctx != NULL && timeout < 0) {
        curg = tzr_current();
    } else {
        return -1;
    }
    if (atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) == 0)
        tzr_run_once(&tzr_netpoll_once, tzr_netpoll_init);
    if (atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) != 1) return -1;

    SOCKET sock = (SOCKET)fd;
    int dir = write != 0;
    tzr_netwait w = {.g = curg, .state = TZR_NW_ARMED, .next = NULL, .timer_seq = 0, .timer_p = NULL};
    uint64_t tseq = 0;

    tzr_win_bucket *b = &tzr_win_buckets[tzr_win_bucket_index(sock)];
    tzr_win_pd *pd = NULL;
    tzr_lock_acquire(&b->lock);
    if (handle != 0 && !open(handle, fd)) {
        tzr_lock_release(&b->lock);
        return 0; /* ready: net.c sees the closed handle */
    }
    for (tzr_win_pd **link = &b->head; *link != NULL; link = &(*link)->hash_next) {
        if ((*link)->sock == sock) {
            tzr_win_pd *cand = *link;
            tzr_lock_acquire(&cand->lock);
            /* If this descriptor belonged to a different handle (or handle == 0 without close) and
             * still has an idle in-flight IRP, detach and cancel it so the new wait uses a fresh pd. */
            if ((handle == 0 || cand->registered_handle != handle)
                && cand->waiter[0] == NULL && cand->waiter[1] == NULL && cand->poll_inflight) {
                *link = cand->hash_next;
                cand->hash_next = NULL;
                cand->closed = 1;
                tzr_win_afd_cancel_locked(cand);
                tzr_lock_release(&cand->lock);
                break;
            }
            pd = cand;
            break;
        }
    }
    if (pd == NULL) {
        pd = tzr_win_pd_alloc(sock);
        if (pd == NULL) {
            tzr_lock_release(&b->lock);
            return -1;
        }
        pd->hash_next = b->head;
        b->head = pd;
        tzr_lock_acquire(&pd->lock);
    }
    tzr_lock_release(&b->lock);

    /* pd->lock is held. */
    if (pd->closed) {
        tzr_lock_release(&pd->lock);
        return 0;
    }
    if (pd->base_sock == NULL || handle == 0 || pd->registered_handle != handle) {
        pd->base_sock = tzr_win_base_socket(sock);
        pd->registered_handle = handle;
    }
    ULONG want = dir ? TZR_AFD_WRITE_EVENTS : TZR_AFD_READ_EVENTS;
    if (pd->waiter[1 - dir] != NULL) want |= (1 - dir) ? TZR_AFD_WRITE_EVENTS : TZR_AFD_READ_EVENTS;
    if (!pd->poll_inflight) {
        if (tzr_win_afd_submit(pd, want) != 0) {
            tzr_lock_release(&pd->lock);
            return -1;
        }
    } else if ((pd->armed_events & want) != want) {
        /* Upgrade an in-flight IRP (e.g. concurrent reader + writer) by cancelling and re-submitting on completion. */
        tzr_win_afd_cancel_locked(pd);
    }
    if (timeout >= 0) {
        tseq = atomic_load_explicit(&pd->timer_seq[dir], memory_order_relaxed) + 1u;
        if (tseq == 0u || tseq == UINT64_MAX) tseq = 1u;
        atomic_store_explicit(&pd->timer_seq[dir], tseq, memory_order_release);
        w.timer_seq = tseq;
        w.timer_p = owner_p;
    }
    w.next = pd->waiter[dir];
    pd->waiter[dir] = &w;
    if (timeout >= 0) tzr_win_pd_sync_timer_active_locked(pd, dir);
    tzr_lock_release(&pd->lock);

    tzr_ctx_netwait cw;
    if (ctx != NULL) {
        int why = tzr_ctx_register_netwait(ctx, &cw, pd, dir, &w);
        if (why != 0) {
            tzr_lock_acquire(&pd->lock);
            (void)tzr_win_pd_unlink_locked(pd, dir, &w);
            tzr_lock_release(&pd->lock);
            return why == 1 ? 2 : 1;
        }
    }

    atomic_fetch_add(&tzr_sched.nnetwait, 1);
    if (timeout >= 0 && atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_ARMED) {
        int64_t when = tzr_deadline(tzr_nanotime(), timeout);
        tzr_ptimer_push(owner_p, when, pd, tseq, dir);
    }
    if (atomic_load_explicit(&w.state, memory_order_acquire) == TZR_NW_ARMED) {
        tzr_park(tzr_netwait_commit, &w, "Net wait");
    }
    atomic_fetch_sub(&tzr_sched.nnetwait, 1);
    if (ctx != NULL) tzr_ctx_unregister_netwait(ctx, &cw);
    int settled = atomic_load_explicit(&w.state, memory_order_acquire);
    return settled == TZR_NW_CANCELED ? 2 : (settled == TZR_NW_TIMEDOUT ? 1 : 0);
}

static int32_t tzr_netpoll_wait(intptr_t fd, int32_t write, int64_t timeout, int32_t (*open)(int64_t, intptr_t),
                                int64_t handle) {
    return tzr_netpoll_wait_ctx(fd, write, timeout, open, handle, NULL);
}

/* Before closesocket, after net.c forgot the handle: detaches the socket's pd from its shard bucket,
 * wakes all waiters immediately, cancels any in-flight AFD poll IRP, and recycles pd once idle. */
static void tzr_netpoll_close(intptr_t fd) {
    if (atomic_load_explicit(&tzr_netpoll_state, memory_order_acquire) != 1) return;
    SOCKET sock = (SOCKET)fd;
    tzr_win_bucket *b = &tzr_win_buckets[tzr_win_bucket_index(sock)];
    tzr_win_pd *pd = NULL;
    tzr_lock_acquire(&b->lock);
    for (tzr_win_pd **link = &b->head; *link != NULL; link = &(*link)->hash_next) {
        if ((*link)->sock == sock) {
            pd = *link;
            *link = pd->hash_next;
            pd->hash_next = NULL;
            break;
        }
    }
    tzr_lock_release(&b->lock);
    if (pd == NULL) return;
    tzr_g_list woke = {0};
    int recycle = 0;
    tzr_lock_acquire(&pd->lock);
    pd->closed = 1;
    tzr_win_pd_wake(pd, 0, &woke);
    tzr_win_pd_wake(pd, 1, &woke);
    if (pd->poll_inflight) {
        tzr_win_afd_cancel_locked(pd);
    } else {
        recycle = 1;
    }
    tzr_lock_release(&pd->lock);
    if (recycle) tzr_win_pd_recycle(pd);
    if (woke.head != NULL) tzr_injectglist(&woke);
}
#endif /* !_WIN32 */

static void tzr_ctx_unref(void *ctx);

/* After the boundary's tzroutines have finished: stops its timers one at a time and lets go of
 * what the runtime holds for each (a timer without a handle is freed with its reference to the
 * channel, a FUNC timer's function is dropped, a context's deadline lets go of its reference to the
 * context, which owns the record; a handle keeps its stopped record). The scope is looked at under
 * the timers' lock before each timer: a fired after_func reserves its tzroutine under that lock,
 * and the timers of a tzroutine that runs again must stay (it may wait for one), so the scope is
 * waited for again first. Returns 1 when it must be waited for again, 0 when its list is empty with
 * nothing left running (a dropped function may have spawned or made a timer). */
static int tzr_boundary_settle(tzr_scope *scope) {
    for (;;) {
        tzr_lock_acquire(&tzr_timers.lock);
        tzr_lock_acquire(&scope->lock);
        int live = scope->live != 0;
        tzr_lock_release(&scope->lock);
        tzr_timer *t = scope->timers;
        if (live || t == NULL) {
            tzr_lock_release(&tzr_timers.lock);
            return live;
        }
        int taken = tzr_timer_take(t);
        tzr_timer_unlist(t);
        void *box = t->box;
        void (*drop)(void *) = t->drop;
        t->box = NULL;
        void *expired = t->kind == TZR_TIMER_CTX && taken ? t->ctx : NULL;
        /* after the lock goes, a handle's record may be freed by its drop on another G */
        tzr_timer *owned = t->handle || t->kind == TZR_TIMER_CTX ? NULL : t;
        tzr_lock_release(&tzr_timers.lock);
        if (taken == 2) tzr_timers_gone(1);
        if (expired) tzr_ctx_unref(expired);
        if (box) drop(box);
        if (owned) {
            tzr_timer_unref(owned->chan, owned->release);
            free(owned);
        }
    }
}

/* ---------------------------------------------------------------- contexts (TZ07) */

/* Context: a tree of cancellation. Every context has a `done` channel (capacity 0, never sent on)
 * that cancel closes, for itself and every descendant. One lock guards every tree (D3), and it is
 * never held together with the timers' lock: a cancel marks under it and stops timers after it.
 *
 * References (`refs`): each Context handle, each live child (to its parent), the deadline timer
 * while it pends, and each AfterFunc. `handles` counts the handles alone: when the last one goes,
 * the deadline timer is stopped early (a child inherits the deadline and has a timer of its own).
 * The last reference unlinks the context from its parent, drops its reference to `done` and frees
 * it, then lets go of its parent's, in a loop. */
typedef struct tzr_ctx tzr_ctx;
typedef struct tzr_ctx_after {
    tzr_timer *timer;            /* a dormant FUNC timer, woken by the cancel */
    tzr_ctx *ctx;                /* holds a reference */
    struct tzr_ctx_after *next, *prev; /* in ctx->afters (tzr_ctx_lock) while listed */
    int listed;
    _Atomic int pins;            /* the handle, and a cancel that is waking the timer */
} tzr_ctx_after;

struct tzr_ctx {
    _Atomic uint64_t refs;
    _Atomic uint64_t handles;
    tzr_ctx *parent;
    tzr_ctx *children, *sibling, *prev_sibling; /* the live children (tzr_ctx_lock) */
    tzr_chan *done;              /* the context holds one reference */
    void (*release)(void *);     /* frees done's block */
    _Atomic int err;             /* written under tzr_ctx_lock: 0 none, 1 canceled, 2 deadline exceeded */
    int armed;                   /* tzr_ctx_lock: the deadline timer may pend */
    int64_t deadline;            /* INT64_MAX: none; fixed at creation */
    tzr_timer timer;             /* CTX */
    tzr_ctx_after *afters;       /* tzr_ctx_lock */
#if (!defined(_WIN32) && !defined(TZR_JSPI)) || defined(TZ_NET_WINSOCK)
    tzr_ctx_netwait *net_waiters; /* tzr_ctx_lock */
#endif
};
static tzr_lock tzr_ctx_lock;
#if defined(TZR_JSPI)
static void (*tzr_jspi_net_ctx_wake)(void *, int32_t);
#endif

/* Closes a channel without asking for the caller's G (the timer thread cancels too). */
static void tzr_chan_shut(tzr_chan *c) { (void)tzr_chan_close(c); }

static void tzr_ctx_unref(void *opaque) {
    tzr_ctx *ctx = opaque;
    while (ctx && atomic_fetch_sub_explicit(&ctx->refs, 1, memory_order_acq_rel) == 1) {
        tzr_ctx *parent = ctx->parent;
        if (parent) {
            tzr_lock_acquire(&tzr_ctx_lock);
            if (ctx->prev_sibling) ctx->prev_sibling->sibling = ctx->sibling;
            else if (parent->children == ctx) parent->children = ctx->sibling;
            if (ctx->sibling) ctx->sibling->prev_sibling = ctx->prev_sibling;
            tzr_lock_release(&tzr_ctx_lock);
        }
        tzr_timer_unref(ctx->done, ctx->release);
        free(ctx);
        ctx = parent;
    }
}

/* Stops the deadline timer of ctx, which a caller took (`armed` was 1) and holds a reference to;
 * lets go of the timer's reference when it was still pending (otherwise the timer thread does). */
static void tzr_ctx_disarm(tzr_ctx *ctx) {
    tzr_lock_acquire(&tzr_timers.lock);
    int taken = tzr_timer_take(&ctx->timer);
    tzr_lock_release(&tzr_timers.lock);
    if (taken == 2) tzr_timers_gone(1);
    if (taken) tzr_ctx_unref(ctx);
}

static void tzr_ctx_after_unpin(tzr_ctx_after *after) {
    if (atomic_fetch_sub_explicit(&after->pins, 1, memory_order_acq_rel) == 1) {
        tsuzuri_tz_timer_free(after->timer);
        tzr_ctx_unref(after->ctx);
        free(after);
    }
}

/* Cancels ctx and its descendants that are not cancelled yet, with `why` (1 canceled, 2 deadline):
 * without recursion, so that a deep tree uses no stack. */
static void tzr_ctx_cancel(tzr_ctx *ctx, int why) {
    size_t count = 0, capacity = 0, ndisarm = 0, nwake = 0, capdisarm = 0, capwake = 0;
    tzr_ctx **stack = NULL, **disarm = NULL;
    tzr_ctx_after **wake = NULL;
#if (!defined(_WIN32) && !defined(TZR_JSPI)) || defined(TZ_NET_WINSOCK)
    tzr_ctx_netwait *net_head = NULL;
#endif
    tzr_lock_acquire(&tzr_ctx_lock);
    if (atomic_load_explicit(&ctx->err, memory_order_relaxed)) {
        tzr_lock_release(&tzr_ctx_lock);
        return;
    }
#define TZR_PUSH(array, n, cap, item)                                              \
    do {                                                                           \
        if ((n) == (cap)) {                                                        \
            size_t grown = (cap) ? (cap) * 2 : 16;                                 \
            void *next = realloc((array), grown * sizeof *(array));                \
            if (next == NULL) tzr_fatal("out of memory");                          \
            (array) = next;                                                        \
            (cap) = grown;                                                         \
        }                                                                          \
        (array)[(n)++] = (item);                                                   \
    } while (0)
    TZR_PUSH(stack, count, capacity, ctx);
    while (count > 0) {
        tzr_ctx *c = stack[--count];
        if (atomic_load_explicit(&c->err, memory_order_relaxed)) continue;
        atomic_store_explicit(&c->err, why, memory_order_release);
        tzr_chan_shut(c->done);
#if defined(TZR_JSPI)
        if (tzr_jspi_net_ctx_wake != NULL) tzr_jspi_net_ctx_wake(c, why);
#endif
#if (!defined(_WIN32) && !defined(TZR_JSPI)) || defined(TZ_NET_WINSOCK)
        for (tzr_ctx_netwait *nw = c->net_waiters; nw != NULL; ) {
            tzr_ctx_netwait *next = nw->next;
            nw->listed = 0;
            tzr_lock_acquire(&nw->done);
            nw->prev = NULL;
            nw->next = net_head;
            net_head = nw;
            nw = next;
        }
        c->net_waiters = NULL;
#endif
        if (c->armed) {
            c->armed = 0;
            atomic_fetch_add(&c->refs, 1);
            TZR_PUSH(disarm, ndisarm, capdisarm, c);
        }
        for (tzr_ctx_after *a = c->afters; a; a = a->next) {
            a->listed = 0;
            atomic_fetch_add(&a->pins, 1);
            TZR_PUSH(wake, nwake, capwake, a);
        }
        c->afters = NULL;
        for (tzr_ctx *child = c->children; child; child = child->sibling) TZR_PUSH(stack, count, capacity, child);
    }
#undef TZR_PUSH
    tzr_lock_release(&tzr_ctx_lock);
#if (!defined(_WIN32) && !defined(TZR_JSPI)) || defined(TZ_NET_WINSOCK)
    if (net_head != NULL) {
        tzr_g_list net_ready = {0};
        int nw_outcome = why == 1 ? TZR_NW_CANCELED : TZR_NW_TIMEDOUT;
        for (tzr_ctx_netwait *nw = net_head; nw != NULL; ) {
            tzr_ctx_netwait *next = nw->next;
            tzr_netpoll_wake_ctx(nw->pd, nw->dir, nw->w, nw_outcome, &net_ready);
            tzr_lock_release(&nw->done);
            nw = next;
        }
        if (net_ready.head != NULL) tzr_injectglist(&net_ready);
    }
#endif
    for (size_t i = 0; i < ndisarm; i++) {
        tzr_ctx_disarm(disarm[i]);
        tzr_ctx_unref(disarm[i]);
    }
    for (size_t i = 0; i < nwake; i++) {
        tzr_timer_wake(wake[i]->timer);
        tzr_ctx_after_unpin(wake[i]);
    }
    free(stack);
    free(disarm);
    free(wake);
}

#if (!defined(_WIN32) && !defined(TZR_JSPI)) || defined(TZ_NET_WINSOCK)
static int tzr_ctx_register_netwait(void *opaque, tzr_ctx_netwait *nw, void *pd, int dir, tzr_netwait *w) {
    tzr_ctx *ctx = opaque;
    nw->ctx = ctx;
    nw->pd = pd;
    nw->w = w;
    nw->dir = dir;
    nw->listed = 0;
    memset(&nw->done, 0, sizeof nw->done);
    nw->next = NULL;
    nw->prev = NULL;
    int expired = 0;
    tzr_lock_acquire(&tzr_ctx_lock);
    int why = atomic_load_explicit(&ctx->err, memory_order_relaxed);
    if (why == 0 && ctx->deadline != INT64_MAX && ctx->deadline <= tzr_nanotime()) {
        expired = 1;
        why = 2;
    }
    if (why == 0) {
        nw->listed = 1;
        nw->next = ctx->net_waiters;
        if (ctx->net_waiters) ctx->net_waiters->prev = nw;
        ctx->net_waiters = nw;
    }
    tzr_lock_release(&tzr_ctx_lock);
    if (expired) {
        tzr_ctx_cancel(ctx, 2);
        why = atomic_load_explicit(&ctx->err, memory_order_acquire);
    }
    return why;
}

static void tzr_ctx_unregister_netwait(void *opaque, tzr_ctx_netwait *nw) {
    tzr_ctx *ctx = opaque;
    tzr_lock_acquire(&tzr_ctx_lock);
    int was_listed = nw->listed;
    if (was_listed) {
        nw->listed = 0;
        if (nw->prev) nw->prev->next = nw->next;
        else ctx->net_waiters = nw->next;
        if (nw->next) nw->next->prev = nw->prev;
    }
    tzr_lock_release(&tzr_ctx_lock);
    if (!was_listed) {
        tzr_lock_acquire(&nw->done);
        tzr_lock_release(&nw->done);
    }
}
#endif

#if !defined(TZR_JSPI)
static int32_t tzr_net_ctx_status(void *opaque) {
    if (opaque == NULL) return 0;
    tzr_ctx *ctx = opaque;
    int32_t err = atomic_load_explicit(&ctx->err, memory_order_acquire);
    if (err != 0) return err;
    if (ctx->deadline != INT64_MAX && ctx->deadline <= tzr_nanotime()) {
        tzr_ctx_cancel(ctx, 2);
        return atomic_load_explicit(&ctx->err, memory_order_acquire);
    }
    return 0;
}
#else
TZR_API void tsuzuri_tz_ctx_precheck(void *opaque, void (*wake)(void *, int32_t)) {
    tzr_jspi_net_ctx_wake = wake;
    tzr_ctx *ctx = opaque;
    int32_t err = atomic_load_explicit(&ctx->err, memory_order_acquire);
    if (err == 0 && ctx->deadline != INT64_MAX && ctx->deadline <= tzr_nanotime()) {
        tzr_ctx_cancel(ctx, 2);
        err = atomic_load_explicit(&ctx->err, memory_order_acquire);
    }
    wake(ctx, err);
}
#endif

/* The deadline timer fired (on the timer thread, without the timers' lock): the timer's reference
 * keeps ctx alive until the end. */
static void tzr_ctx_expire(void *opaque) {
    tzr_ctx *ctx = opaque;
    tzr_lock_acquire(&tzr_ctx_lock);
    ctx->armed = 0;
    tzr_lock_release(&tzr_ctx_lock);
    tzr_ctx_cancel(ctx, 2);
    tzr_ctx_unref(ctx);
}

/* Context.background (parent NULL), with_cancel (deadline INT64_MAX), with_deadline and
 * with_timeout. `block` is the done channel's block from the generated code, freed with `release`.
 * A child of a cancelled context is cancelled with the same reason; a deadline later than the
 * parent's is the parent's; a deadline that has passed cancels at once. */
TZR_API void *tsuzuri_tz_ctx_new(void *parent_handle, int64_t deadline, void *block, void (*release)(void *)) {
    tzr_start();
    tzr_ctx *parent = parent_handle;
    tzr_ctx *ctx = calloc(1, sizeof *ctx);
    if (ctx == NULL) tzr_fatal("out of memory");
    tsuzuri_tz_chan_init(block, 1, 0);
    ctx->done = block;
    ctx->release = release;
    atomic_store(&ctx->refs, 1);
    atomic_store(&ctx->handles, 1);
    ctx->deadline = deadline;
    ctx->timer.kind = TZR_TIMER_CTX;
    ctx->timer.ctx = ctx;
    ctx->timer.state = TZR_TIMER_STOPPED;
    int inherited = 0;
    if (parent) {
        atomic_fetch_add(&parent->refs, 1);
        ctx->parent = parent;
        if (parent->deadline < ctx->deadline) ctx->deadline = parent->deadline;
        tzr_lock_acquire(&tzr_ctx_lock);
        int parent_err = atomic_load_explicit(&parent->err, memory_order_relaxed);
        if (parent_err) {
            atomic_store_explicit(&ctx->err, parent_err, memory_order_release);
            tzr_chan_shut(ctx->done);
            inherited = 1;
        }
        ctx->sibling = parent->children;
        if (parent->children) parent->children->prev_sibling = ctx;
        parent->children = ctx;
        tzr_lock_release(&tzr_ctx_lock);
    }
    if (inherited || ctx->deadline == INT64_MAX) return ctx;
    if (ctx->deadline <= tzr_nanotime()) {
        tzr_ctx_cancel(ctx, 2);
        return ctx;
    }
    atomic_fetch_add(&ctx->refs, 1); /* the timer's */
    ctx->timer.when = ctx->deadline;
    tzr_timer_arm(&ctx->timer, tzr_timer_scope(tzr_current()), 0);
    /* a cancel that came before `armed` did not see the timer: stop it here */
    tzr_lock_acquire(&tzr_ctx_lock);
    int late = atomic_load_explicit(&ctx->err, memory_order_relaxed) != 0;
    if (!late) ctx->armed = 1;
    tzr_lock_release(&tzr_ctx_lock);
    if (late) tzr_ctx_disarm(ctx);
    return ctx;
}

/* Context.with_timeout: the deadline is the nanoseconds from now; one that overflows is the latest
 * deadline (INT64_MAX - 1, since INT64_MAX is none). */
TZR_API void *tsuzuri_tz_ctx_timeout(void *parent, int64_t nanoseconds, void *block, void (*release)(void *)) {
    int64_t now = tzr_nanotime();
    int64_t deadline = nanoseconds >= INT64_MAX - now ? INT64_MAX - 1 : now + nanoseconds;
    return tsuzuri_tz_ctx_new(parent, deadline, block, release);
}

/* Context.cancel: a root (Context.background) is never cancelled, so the call does nothing to it. */
TZR_API void tsuzuri_tz_ctx_cancel(void *ctx) {
    if (((tzr_ctx *)ctx)->parent == NULL) return;
    (void)tzr_current(); /* a host thread counts as running while it wakes (the detector) */
    tzr_ctx_cancel(ctx, 1);
}

/* 0 none, 1 canceled, 2 deadline exceeded. */
TZR_API int32_t tsuzuri_tz_ctx_err(void *opaque) {
    tzr_ctx *ctx = opaque;
    return atomic_load_explicit(&ctx->err, memory_order_acquire);
}

/* INT64_MAX: none. */
TZR_API int64_t tsuzuri_tz_ctx_deadline(void *ctx) { return ((tzr_ctx *)ctx)->deadline; }

/* Context.done: one more handle of the done channel. */
TZR_API void *tsuzuri_tz_ctx_done(void *ctx) {
    tzr_chan *c = ((tzr_ctx *)ctx)->done;
    tsuzuri_tz_chan_share(c);
    return c;
}

TZR_API void tsuzuri_tz_ctx_share(void *opaque) {
    tzr_ctx *ctx = opaque;
    atomic_fetch_add(&ctx->handles, 1);
    atomic_fetch_add(&ctx->refs, 1);
}

/* The drop of a Context handle. */
TZR_API void tsuzuri_tz_ctx_release(void *opaque) {
    tzr_ctx *ctx = opaque;
    if (atomic_fetch_sub_explicit(&ctx->handles, 1, memory_order_acq_rel) == 1) {
        tzr_lock_acquire(&tzr_ctx_lock);
        int armed = ctx->armed;
        ctx->armed = 0;
        tzr_lock_release(&tzr_ctx_lock);
        if (armed) tzr_ctx_disarm(ctx);
    }
    tzr_ctx_unref(ctx);
}

/* Context.after_func (TZ07 Phase 3): the function runs on a new tzroutine once ctx is cancelled (at
 * once when it is already). The record is the AfterFunc handle's; its timer is a dormant FUNC timer
 * of the caller's boundary (the end of the boundary drops a function that never ran). */
TZR_API void *tsuzuri_tz_ctx_after(void *opaque, void *block, void (*release)(void *), void (*run)(void *),
                                   void (*drop)(void *), void *box) {
    tzr_ctx *ctx = opaque;
    tzr_ctx_after *after = calloc(1, sizeof *after);
    if (after == NULL) tzr_fatal("out of memory");
    after->timer = tzr_timer_record(block, release, INT64_MAX, 0, TZR_TIMER_FUNC, 1, run, drop, box);
    after->ctx = ctx;
    atomic_store(&after->pins, 1);
    atomic_fetch_add(&ctx->refs, 1);
    tzr_timer_arm(after->timer, tzr_timer_scope(tzr_current()), 1);
    tzr_lock_acquire(&tzr_ctx_lock);
    int cancelled = atomic_load_explicit(&ctx->err, memory_order_relaxed) != 0;
    if (!cancelled) {
        after->listed = 1;
        after->next = ctx->afters;
        if (ctx->afters) ctx->afters->prev = after;
        ctx->afters = after;
    }
    tzr_lock_release(&tzr_ctx_lock);
    if (cancelled) tzr_timer_wake(after->timer);
    return after;
}

/* Context.stop_after: 1 when the function had not started. */
TZR_API int32_t tsuzuri_tz_ctx_stop_after(void *after) {
    return tsuzuri_tz_timer_stop(((tzr_ctx_after *)after)->timer);
}

/* The drop of an AfterFunc: it never runs after this; a function that has not run is dropped here,
 * on the thread that drops the handle. The last pin may be a cancel's on the timer thread, which
 * then frees the records only: a drop there could run code that waits for that thread. */
TZR_API void tsuzuri_tz_ctx_free_after(void *opaque) {
    tzr_ctx_after *after = opaque;
    tzr_lock_acquire(&tzr_ctx_lock);
    if (after->listed) {
        after->listed = 0;
        if (after->prev) after->prev->next = after->next;
        else after->ctx->afters = after->next;
        if (after->next) after->next->prev = after->prev;
    }
    tzr_lock_release(&tzr_ctx_lock);
    (void)tsuzuri_tz_timer_stop(after->timer);
    tzr_timer *t = after->timer;
    tzr_lock_acquire(&tzr_timers.lock);
    void *box = t->box;
    t->box = NULL;
    tzr_lock_release(&tzr_timers.lock);
    if (box) t->drop(box);
    tzr_ctx_after_unpin(after);
}

/* ---------------------------------------------------------------- select */

/* One case of a select, built by the generated code in a stack array. */
typedef struct tzr_scase {
    tzr_chan *c;
    void *elem;      /* send: the value; recv: where the item goes */
    int32_t send;    /* 1 send, 0 recv */
    int32_t pad;
#if defined(TZR_JSPI)
    union {
        tzr_sudog sudog;      /* 28 bytes on wasm32 */
        uint64_t scratch[6];
    };
#else
    tzr_sudog sudog;  /* scratch for the runtime */
#endif
} tzr_scase;

#if defined(TZR_JSPI)
_Static_assert(sizeof(tzr_scase) == 64, "the generated code lays out a case as { ptr, ptr, i32, i32, [6 x i64] }");
#else
_Static_assert(sizeof(tzr_sudog) == 48, "a sudog is 6 words");
_Static_assert(sizeof(tzr_scase) == 72, "the generated code lays out a case as { ptr, ptr, i32, i32, [6 x i64] }");
#endif

typedef struct {
    tzr_scase *cases;
    uint16_t *lockorder;
    int64_t n;
} tzr_selock;

static void tzr_sellock(tzr_scase *cases, uint16_t *lockorder, int64_t n) {
    tzr_chan *last = NULL;
    for (int64_t i = 0; i < n; i++) {
        tzr_chan *c = cases[lockorder[i]].c;
        if (c != last) tzr_lock_acquire(&c->lock);
        last = c;
    }
}

static void tzr_selunlock(tzr_scase *cases, uint16_t *lockorder, int64_t n) {
    /* in reverse, and once per channel */
    for (int64_t i = n - 1; i >= 0; i--) {
        tzr_chan *c = cases[lockorder[i]].c;
        if (i > 0 && cases[lockorder[i - 1]].c == c) continue;
        tzr_lock_release(&c->lock);
    }
}

/* tzr_ready_unlock for the locks of a select. */
static void tzr_ready_selunlock(tzr_g *g, tzr_scase *cases, uint16_t *lockorder, int64_t n) {
    if (g->kind == TZR_KIND_THREAD) {
        tzr_ready(g);
        tzr_selunlock(cases, lockorder, n);
    } else {
        tzr_selunlock(cases, lockorder, n);
        tzr_ready(g);
    }
}

static void tzr_selunlock_arg(void *arg) {
    tzr_selock *s = arg;
    tzr_selunlock(s->cases, s->lockorder, s->n);
}

/* Returns the index of the chosen case, or -1 when block is 0 and no case was ready (the
 * `default` arm). *ok is 1 when a recv case got an item and 0 when its channel was closed; a send
 * case on a closed channel returns with *ok = 0 and the generated code traps. Returns -2 for a
 * doomed pseudo-G. n == 0 with block parks forever. n <= 65535. */
static int64_t tzr_select(tzr_scase *cases, int64_t n, int32_t block, int32_t *ok, uint16_t *pollorder, uint16_t *lockorder);

TZR_API int64_t tsuzuri_tz_select(tzr_scase *cases, int64_t n, int32_t block, int32_t *ok) {
    /* The two orders take 4 bytes a case: a few cases on the stack, more on the heap, so that a
     * select of 65,535 cases fits a 64 KiB stack and cannot jump over its guard. */
    enum { TZR_SELECT_STACK = 64 };
    if (n <= TZR_SELECT_STACK) {
        uint16_t orders[2 * TZR_SELECT_STACK];
        return tzr_select(cases, n, block, ok, orders, orders + TZR_SELECT_STACK);
    }
    uint16_t *orders = malloc((size_t)n * 2 * sizeof *orders);
    if (orders == NULL) tzr_fatal("out of memory");
    int64_t chosen = tzr_select(cases, n, block, ok, orders, orders + n);
    free(orders);
    return chosen;
}

static int64_t tzr_select(tzr_scase *cases, int64_t n, int32_t block, int32_t *ok, uint16_t *pollorder, uint16_t *lockorder) {
    tzr_g *g = tzr_current();
    *ok = 0;
    if (n == 0) {
        if (!block) return -1;
        return tzr_park(NULL, NULL, "select (no cases)") ? -2 : -1;
    }
    /* pollorder: uniform random permutation (Fisher-Yates) */
    for (int64_t i = 0; i < n; i++) {
        int64_t j = (int64_t)(tzr_rand(&g->rand) % (uint64_t)(i + 1));
        pollorder[i] = pollorder[j];
        pollorder[j] = (uint16_t)i;
    }
    /* lockorder: by channel address, with a heap sort (O(n log n) in place, as Go does) built from
     * pollorder; cases of one channel end up next to each other */
#define TZR_CASE_KEY(k) ((uintptr_t)cases[k].c)
    for (int64_t i = 0; i < n; i++) {
        int64_t j = i;
        uint16_t k = pollorder[i];
        while (j > 0 && TZR_CASE_KEY(lockorder[(j - 1) / 2]) < TZR_CASE_KEY(k)) {
            lockorder[j] = lockorder[(j - 1) / 2];
            j = (j - 1) / 2;
        }
        lockorder[j] = k;
    }
    for (int64_t i = n - 1; i > 0; i--) {
        uint16_t k = lockorder[i];
        lockorder[i] = lockorder[0];
        int64_t j = 0;
        for (;;) {
            int64_t child = 2 * j + 1;
            if (child >= i) break;
            if (child + 1 < i && TZR_CASE_KEY(lockorder[child]) < TZR_CASE_KEY(lockorder[child + 1])) child++;
            if (TZR_CASE_KEY(k) >= TZR_CASE_KEY(lockorder[child])) break;
            lockorder[j] = lockorder[child];
            j = child;
        }
        lockorder[j] = k;
    }
#undef TZR_CASE_KEY
    tzr_sellock(cases, lockorder, n);
    /* pass 1: a ready case */
    for (int64_t k = 0; k < n; k++) {
        int64_t i = pollorder[k];
        tzr_scase *cs = &cases[i];
        tzr_chan *c = cs->c;
        if (cs->send) {
            if (c->closed) {
                tzr_selunlock(cases, lockorder, n);
                return i;
            }
            tzr_sudog *s = tzr_dequeue(&c->recvq);
            if (s) {
                tzr_send_to(c, s, cs->elem);
                tzr_ready_selunlock(s->g, cases, lockorder, n);
                *ok = 1;
                return i;
            }
            if (c->count < c->capacity) {
                memcpy(TZR_CHAN_BUF(c, c->sendx), cs->elem, c->elem_size);
                c->sendx = (c->sendx + 1) % c->capacity;
                c->count++;
                tzr_selunlock(cases, lockorder, n);
                *ok = 1;
                return i;
            }
        } else {
            tzr_sudog *s = tzr_dequeue(&c->sendq);
            if (s) {
                tzr_recv_from(c, s, cs->elem);
                tzr_ready_selunlock(s->g, cases, lockorder, n);
                *ok = 1;
                return i;
            }
            if (c->count > 0) {
                memcpy(cs->elem, TZR_CHAN_BUF(c, c->recvx), c->elem_size);
                c->recvx = (c->recvx + 1) % c->capacity;
                c->count--;
                tzr_selunlock(cases, lockorder, n);
                *ok = 1;
                return i;
            }
            if (c->closed) {
                tzr_selunlock(cases, lockorder, n);
                return i;
            }
        }
    }
    if (!block) {
        tzr_selunlock(cases, lockorder, n);
        return -1;
    }
    /* pass 2: wait on every case */
    atomic_store(&g->select_done, 0);
    g->param = NULL;
    for (int64_t k = 0; k < n; k++) {
        int64_t i = pollorder[k]; /* random, so that cases on one channel are woken alike */
        tzr_scase *cs = &cases[i];
        cs->sudog = (tzr_sudog){.g = g, .elem = cs->elem, .c = cs->c, .is_select = 1};
        tzr_enqueue(cs->send ? &cs->c->sendq : &cs->c->recvq, &cs->sudog);
    }
    tzr_selock arg = {cases, lockorder, n};
    if (tzr_park(tzr_selunlock_arg, &arg, "select")) {
        /* The detector woke it: cancel every case, unless a waker chose one first (with its channel
         * locked, so that wake is over and pass 3 below finishes the select normally). */
        tzr_sellock(cases, lockorder, n);
        if (g->param == NULL) {
            for (int64_t i = 0; i < n; i++) tzr_unlink(cases[i].send ? &cases[i].c->sendq : &cases[i].c->recvq, &cases[i].sudog);
            tzr_selunlock(cases, lockorder, n);
            return -2;
        }
        tzr_selunlock(cases, lockorder, n);
    }
    /* pass 3: the waker set g->param to the winning sudog; leave the other queues */
    tzr_sellock(cases, lockorder, n);
    tzr_sudog *won = g->param;
    int64_t chosen = -1;
    for (int64_t i = 0; i < n; i++) {
        tzr_scase *cs = &cases[i];
        if (&cs->sudog == won) chosen = i;
        else tzr_unlink(cs->send ? &cs->c->sendq : &cs->c->recvq, &cs->sudog);
    }
    tzr_selunlock(cases, lockorder, n);
    if (chosen < 0) tzr_fatal("select woke without a case");
    *ok = won->success;
    return chosen;
}
#else
/* ---------------------------------------------------------------- select (one thread) */

/* A case as the generated code lays it out, `{ ptr, ptr, i32, i32, [6 x i64] }`, whatever the
 * size of a pointer. */
typedef struct tzr_scase {
    tzr_chan *c;
    void *elem;
    int32_t send;
    int32_t pad;
    uint64_t scratch[6];
} tzr_scase;

/* With one thread no queue holds a waiter, so a case is ready when it can complete at once; among
 * the ready cases one is chosen uniformly (reservoir sampling, as the native select's random order
 * does). A select that would wait returns -2, the deadlock status, and the generated code traps. */
TZR_API int64_t tsuzuri_tz_select(tzr_scase *cases, int64_t n, int32_t block, int32_t *ok) {
    tzr_g *g = tzr_current();
    *ok = 0;
    int64_t chosen = -1;
    uint64_t ready = 0;
    for (int64_t i = 0; i < n; i++) {
        tzr_chan *c = cases[i].c;
        int now = cases[i].send ? (c->closed || c->count < c->capacity) : (c->count > 0 || c->closed);
        if (now && tzr_rand(&g->rand) % ++ready == 0) chosen = i;
    }
    if (chosen < 0) return block ? -2 : -1;
    tzr_scase *cs = &cases[chosen];
    tzr_chan *c = cs->c;
    if (cs->send) {
        if (c->closed) return chosen; /* *ok == 0: the generated code traps */
        memcpy(TZR_CHAN_BUF(c, c->sendx), cs->elem, c->elem_size);
        c->sendx = (c->sendx + 1) % c->capacity;
        c->count++;
        *ok = 1;
    } else if (c->count > 0) {
        memcpy(cs->elem, TZR_CHAN_BUF(c, c->recvx), c->elem_size);
        c->recvx = (c->recvx + 1) % c->capacity;
        c->count--;
        *ok = 1;
    }
    return chosen; /* a receive from a closed and empty channel: *ok == 0 */
}
#endif /* TZR_SINGLE */

/* ---------------------------------------------------------------- anchors (W23) */

enum {
    TZR_ANCHOR_FREE = 0,
    TZR_ANCHOR_LIVE = 1,
    TZR_ANCHOR_DYING = 2,
};

#define TZR_ANCHOR_CHUNK 256u
#define TZR_ANCHOR_IDX_MASK 0xFFFFFFu
#define TZR_ANCHOR_MAX_SLOTS 0xFFFFFFu
#define TZR_ANCHOR_EPOCH_MAX 0x7FFFu

typedef struct tzr_anchor_slot {
    uint32_t generation; /* 1..tzr_anchor_gen_max; 0 when retired */
    uint32_t state;      /* FREE, LIVE, DYING */
    uint64_t owner;      /* creating OS thread's monotonic anchor id */
    uint64_t pinned_gid; /* creating tzroutine's id when pinned on M, else 0 */
    const void *type;    /* descriptor of T */
    void *box;           /* heap box allocated by generated code */
    void (*drop)(void *);/* drops value in box and frees box */
    _Atomic uint32_t readers;
    uint32_t writer;
    uint32_t next_free;
    uint16_t retired;
    uint16_t detached;   /* a shared anchor that Anchor.release_shared releases, not its owner's drop */
} tzr_anchor_slot;

static uint32_t tzr_anchor_gen_max = 0xFFFFFFu;

static struct {
    tzr_lock lock;
    tzr_anchor_slot **chunks;
    uint32_t chunk_count;
    uint32_t chunk_cap;
    uint32_t slot_count;
    uint32_t free_head;
    uint32_t live;
    uint32_t active;
    uint32_t epoch;
#if !defined(TZR_SINGLE) && !defined(TZR_JSPI)
    uint32_t watched;    /* shared slot watched by deadlock detection, or UINT32_MAX */
    void (*gone)(void);
#endif
    void (*release)(void *);
} tzr_anchors;

static inline tzr_anchor_slot *tzr_anchor_at(uint32_t idx) {
    return &tzr_anchors.chunks[idx / TZR_ANCHOR_CHUNK][idx % TZR_ANCHOR_CHUNK];
}

typedef struct {
    tzr_anchor_slot **chunks;
    uint32_t count;
    void (*release)(void *);
} tzr_anchor_detached;

/* Must be called with tzr_anchors.lock held when a DYING slot's borrow & drop have completed. */
static tzr_anchor_detached tzr_anchor_finish_dying(uint32_t idx, void (**again)(void)) {
    tzr_anchor_detached detached = {NULL, 0, NULL};
    tzr_anchor_slot *slot = tzr_anchor_at(idx);
    slot->state = TZR_ANCHOR_FREE;
    slot->type = NULL;
    slot->drop = NULL;
    slot->owner = 0;
#if !defined(TZR_SINGLE) && !defined(TZR_JSPI)
    if (tzr_anchors.watched == idx) {
        tzr_anchors.watched = UINT32_MAX;
        if (again != NULL) *again = tzr_anchors.gone;
        tzr_anchors.gone = NULL;
    }
#else
    (void)again;
#endif
    if (!slot->retired) {
        slot->next_free = tzr_anchors.free_head;
        tzr_anchors.free_head = idx;
    }
    if (--tzr_anchors.active == 0 && tzr_anchors.epoch < TZR_ANCHOR_EPOCH_MAX) {
        detached.chunks = tzr_anchors.chunks;
        detached.count = tzr_anchors.chunk_count;
        detached.release = tzr_anchors.release;
        tzr_anchors.chunks = NULL;
        tzr_anchors.chunk_count = 0;
        tzr_anchors.chunk_cap = 0;
        tzr_anchors.slot_count = 0;
        tzr_anchors.free_head = UINT32_MAX;
        tzr_anchors.epoch++;
    }
    return detached;
}

#if !defined(TZR_SINGLE) && !defined(TZR_JSPI)
/* Runs with tzr_sched.lock held just before reporting deadlock: remembers one live or dying shared
 * slot so only its finish re-runs deadlock detection (GB37). */
static int tzr_anchor_watch(void (*again)(void)) {
    tzr_lock_acquire(&tzr_anchors.lock);
    if (tzr_anchors.watched != UINT32_MAX) {
        tzr_anchors.gone = again;
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    for (uint32_t idx = 0; idx < tzr_anchors.slot_count; idx++) {
        tzr_anchor_slot *slot = tzr_anchor_at(idx);
        if (slot->state != TZR_ANCHOR_FREE && slot->owner == 0) {
            tzr_anchors.watched = idx;
            tzr_anchors.gone = again;
            tzr_lock_release(&tzr_anchors.lock);
            return 1;
        }
    }
    tzr_lock_release(&tzr_anchors.lock);
    return 0;
}
#endif

static void tzr_anchor_free_detached(tzr_anchor_detached d) {
    if (d.release == NULL || d.chunks == NULL) return;
    for (uint32_t i = 0; i < d.count; i++) {
        d.release(d.chunks[i]);
    }
    d.release(d.chunks);
}

static void tzr_anchor_drop_shared(uint32_t idx, tzr_anchor_slot *slot) {
    void *box = slot->box;
    void (*drop)(void *) = slot->drop;
    if (box != NULL && drop != NULL) drop(box);
    tzr_lock_acquire(&tzr_anchors.lock);
    slot->box = NULL;
    void (*again)(void) = NULL;
    tzr_anchor_detached detached = tzr_anchor_finish_dying(idx, &again);
    tzr_lock_release(&tzr_anchors.lock);
    tzr_anchor_free_detached(detached);
#if !defined(TZR_SINGLE) && !defined(TZR_JSPI)
    if (again != NULL) again();
#endif
}

/* An anchor of the calling thread (W23), or with `shared` one that every thread reads (M09 Phase 3):
 * its owner is 0, which no thread's id is, and its creator is not pinned. */
static int64_t tzr_anchor_new(void *box, const void *type, void (*drop)(void *),
                              void *(*alloc)(int64_t), void (*release)(void *), int shared) {
    uint64_t pinned_gid = shared ? 0 : tzr_anchor_pin_current();
    uint64_t owner = shared ? 0 : tzr_anchor_thread_id();
    tzr_anchor_slot *spare_chunk = NULL;
    tzr_anchor_slot **spare_table = NULL;
    uint32_t spare_cap = 0;

    for (;;) {
        tzr_lock_acquire(&tzr_anchors.lock);
        if (tzr_anchors.epoch == 0) {
            tzr_anchors.epoch = 1;
            tzr_anchors.free_head = UINT32_MAX;
#if !defined(TZR_SINGLE) && !defined(TZR_JSPI)
            tzr_anchors.watched = UINT32_MAX;
            atomic_store_explicit(&tsuzuri_tz_anchor_waits_hook, tzr_anchor_watch, memory_order_release);
#endif
        }
        tzr_anchors.release = release;
        if (tzr_anchors.live >= TZR_ANCHOR_MAX_SLOTS) {
            tzr_lock_release(&tzr_anchors.lock);
            tzr_anchor_overflow();
        }
        if (spare_table != NULL && tzr_anchors.chunk_count == tzr_anchors.chunk_cap && spare_cap > tzr_anchors.chunk_cap) {
            if (tzr_anchors.chunks != NULL) {
                memcpy(spare_table, tzr_anchors.chunks, tzr_anchors.chunk_count * sizeof(tzr_anchor_slot *));
            }
            tzr_anchor_slot **old = tzr_anchors.chunks;
            tzr_anchors.chunks = spare_table;
            tzr_anchors.chunk_cap = spare_cap;
            spare_table = old;
            spare_cap = 0;
        }
        if (spare_chunk != NULL && tzr_anchors.slot_count == tzr_anchors.chunk_count * TZR_ANCHOR_CHUNK &&
            tzr_anchors.chunk_count < tzr_anchors.chunk_cap) {
            tzr_anchors.chunks[tzr_anchors.chunk_count++] = spare_chunk;
            spare_chunk = NULL;
        }

        uint32_t idx = UINT32_MAX;
        if (tzr_anchors.free_head != UINT32_MAX) {
            idx = tzr_anchors.free_head;
            tzr_anchor_slot *slot = tzr_anchor_at(idx);
            tzr_anchors.free_head = slot->next_free;
        } else if (tzr_anchors.slot_count < tzr_anchors.chunk_count * TZR_ANCHOR_CHUNK) {
            if (tzr_anchors.slot_count >= TZR_ANCHOR_MAX_SLOTS) {
                tzr_lock_release(&tzr_anchors.lock);
                tzr_anchor_overflow();
            }
            idx = tzr_anchors.slot_count++;
            tzr_anchor_slot *slot = tzr_anchor_at(idx);
            slot->generation = 1;
            slot->retired = 0;
        }

        if (idx != UINT32_MAX) {
            tzr_anchor_slot *slot = tzr_anchor_at(idx);
            slot->state = TZR_ANCHOR_LIVE;
            slot->owner = owner;
            slot->pinned_gid = pinned_gid;
            slot->type = type;
            slot->box = box;
            slot->drop = drop;
            atomic_init(&slot->readers, shared ? 1u : 0u);
            slot->writer = 0;
            slot->detached = 0;
            slot->next_free = UINT32_MAX;
            tzr_anchors.live++;
            tzr_anchors.active++;
            int64_t token = ((int64_t)tzr_anchors.epoch << 48) |
                            ((int64_t)slot->generation << 24) |
                            (int64_t)(idx + 1u);
            tzr_lock_release(&tzr_anchors.lock);
            if (spare_chunk != NULL) release(spare_chunk);
            if (spare_table != NULL) release(spare_table);
            return token;
        }

        if (tzr_anchors.slot_count >= TZR_ANCHOR_MAX_SLOTS) {
            tzr_lock_release(&tzr_anchors.lock);
            tzr_anchor_overflow();
        }
        uint32_t need_cap = 0;
        if (tzr_anchors.chunk_count == tzr_anchors.chunk_cap) {
            need_cap = tzr_anchors.chunk_cap ? tzr_anchors.chunk_cap * 2u : 16u;
        }
        tzr_lock_release(&tzr_anchors.lock);

        if (spare_table != NULL) {
            release(spare_table);
            spare_table = NULL;
        }
        if (need_cap > 0) {
            spare_table = (tzr_anchor_slot **)alloc((int64_t)(need_cap * sizeof(tzr_anchor_slot *)));
            memset(spare_table, 0, need_cap * sizeof(tzr_anchor_slot *));
            spare_cap = need_cap;
        }
        if (spare_chunk == NULL) {
            spare_chunk = (tzr_anchor_slot *)alloc((int64_t)(TZR_ANCHOR_CHUNK * sizeof(tzr_anchor_slot)));
            memset(spare_chunk, 0, TZR_ANCHOR_CHUNK * sizeof(tzr_anchor_slot));
        }
    }
}

TZR_API int64_t tsuzuri_tz_anchor_create(void *box, const void *type, void (*drop)(void *),
                                         void *(*alloc)(int64_t), void (*release)(void *)) {
    return tzr_anchor_new(box, type, drop, alloc, release, 0);
}

TZR_API int64_t tsuzuri_tz_anchor_create_shared(void *box, const void *type, void (*drop)(void *),
                                                void *(*alloc)(int64_t), void (*release)(void *)) {
    return tzr_anchor_new(box, type, drop, alloc, release, 1);
}

/* GB37: a host thread that takes a value that may wake a wait out of a shared anchor joins the
 * runtime before the read ends, so releasing the anchor does not leave it uncounted. */
TZR_API void tsuzuri_tz_anchor_joins(void) {
#if !defined(TZR_SINGLE)
    (void)tzr_current();
#endif
}

/* Anchor.read_shared: begins a read of a shared anchor on any thread, one that has not joined the
 * runtime too. Status: 0 = ok, 1 = Stale, 2 = WrongType (another value type, or an anchor of one
 * thread). tsuzuri_tz_anchor_end_shared(token, slot) ends the read; the last holder of a retired
 * anchor (the retiring call or the last read) drops its value. */
TZR_API int32_t tsuzuri_tz_anchor_begin_shared(int64_t token, const void *type, void **box, void **slot_out) {
    if (token <= 0) return 1;
    uint32_t idx1 = (uint32_t)((uint64_t)token & TZR_ANCHOR_IDX_MASK);
    uint32_t gen = (uint32_t)(((uint64_t)token >> 24) & TZR_ANCHOR_IDX_MASK);
    uint32_t epoch = (uint32_t)(((uint64_t)token >> 48) & TZR_ANCHOR_EPOCH_MAX);
    if (idx1 == 0 || gen == 0 || epoch == 0) return 1;
    uint32_t idx = idx1 - 1u;

    tzr_lock_acquire(&tzr_anchors.lock);
    if (epoch != tzr_anchors.epoch || idx >= tzr_anchors.slot_count) {
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    tzr_anchor_slot *slot = tzr_anchor_at(idx);
    if (slot->state != TZR_ANCHOR_LIVE || slot->generation != gen) {
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    if (slot->owner != 0 || slot->type != type) {
        tzr_lock_release(&tzr_anchors.lock);
        return 2;
    }
    atomic_fetch_add_explicit(&slot->readers, 1u, memory_order_relaxed);
    *box = slot->box;
    *slot_out = slot;
    tzr_lock_release(&tzr_anchors.lock);
    return 0;
}

/* Ends a read started by tsuzuri_tz_anchor_begin_shared without taking the table lock unless this
 * read was the last holder of a retired anchor (GB37). */
TZR_API void tsuzuri_tz_anchor_end_shared(int64_t token, void *slot_ptr) {
    tzr_anchor_slot *slot = (tzr_anchor_slot *)slot_ptr;
    if (atomic_fetch_sub_explicit(&slot->readers, 1u, memory_order_acq_rel) != 1u) return;
    uint32_t idx = (uint32_t)((uint64_t)token & TZR_ANCHOR_IDX_MASK) - 1u;
    tzr_anchor_drop_shared(idx, slot);
}

/* Status: 0 = ok, 1 = Stale, 2 = WrongType, 3 = WrongThread, 4 = Busy.
 * Check order (W23 spec 2): Stale -> WrongThread -> WrongType -> Busy. A shared anchor belongs to no
 * thread and is read with Anchor.read_shared only: WrongType. */
TZR_API int32_t tsuzuri_tz_anchor_begin(int64_t token, const void *type, int32_t exclusive, void **box) {
    if (token <= 0) return 1;
    uint32_t idx1 = (uint32_t)((uint64_t)token & TZR_ANCHOR_IDX_MASK);
    uint32_t gen = (uint32_t)(((uint64_t)token >> 24) & TZR_ANCHOR_IDX_MASK);
    uint32_t epoch = (uint32_t)(((uint64_t)token >> 48) & TZR_ANCHOR_EPOCH_MAX);
    if (idx1 == 0 || gen == 0 || epoch == 0) return 1;
    uint64_t caller = tzr_anchor_thread_id();
    uint32_t idx = idx1 - 1u;

    tzr_lock_acquire(&tzr_anchors.lock);
    if (epoch != tzr_anchors.epoch || idx >= tzr_anchors.slot_count) {
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    tzr_anchor_slot *slot = tzr_anchor_at(idx);
    if (slot->state != TZR_ANCHOR_LIVE || slot->generation != gen) {
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    if (slot->owner == 0) {
        tzr_lock_release(&tzr_anchors.lock);
        return 2;
    }
    if (slot->owner != caller) {
        tzr_lock_release(&tzr_anchors.lock);
        return 3;
    }
    if (slot->type != type) {
        tzr_lock_release(&tzr_anchors.lock);
        return 2;
    }
    if (exclusive) {
        if (slot->writer != 0 || atomic_load_explicit(&slot->readers, memory_order_relaxed) != 0) {
            tzr_lock_release(&tzr_anchors.lock);
            return 4;
        }
        slot->writer = 1;
    } else {
        if (slot->writer != 0) {
            tzr_lock_release(&tzr_anchors.lock);
            return 4;
        }
        atomic_store_explicit(&slot->readers, atomic_load_explicit(&slot->readers, memory_order_relaxed) + 1u,
                              memory_order_relaxed);
    }
    *box = slot->box;
    tzr_lock_release(&tzr_anchors.lock);
    return 0;
}

/* Ends a borrow started by tsuzuri_tz_anchor_begin. Returns 1 if the owner is still LIVE, 0 if DYING. */
TZR_API int32_t tsuzuri_tz_anchor_end(int64_t token, int32_t exclusive) {
    uint32_t idx = (uint32_t)((uint64_t)token & TZR_ANCHOR_IDX_MASK) - 1u;
    tzr_lock_acquire(&tzr_anchors.lock);
    tzr_anchor_slot *slot = tzr_anchor_at(idx);
    if (exclusive) {
        slot->writer = 0;
        if (slot->state == TZR_ANCHOR_LIVE) {
            tzr_lock_release(&tzr_anchors.lock);
            return 1;
        }
        /* DYING: the value was already moved out by update; generated code drops new_val and frees box. */
        uint64_t pinned_gid = slot->pinned_gid;
        slot->pinned_gid = 0;
        slot->box = NULL;
        tzr_anchor_detached detached = tzr_anchor_finish_dying(idx, NULL);
        tzr_lock_release(&tzr_anchors.lock);
        tzr_anchor_free_detached(detached);
        tzr_anchor_unpin_current(pinned_gid);
        return 0;
    }
    uint32_t left = atomic_load_explicit(&slot->readers, memory_order_relaxed) - 1u;
    atomic_store_explicit(&slot->readers, left, memory_order_relaxed);
    if (slot->state == TZR_ANCHOR_LIVE) {
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    if (left > 0) {
        tzr_lock_release(&tzr_anchors.lock);
        return 0;
    }
    void *box = slot->box;
    void (*drop)(void *) = slot->drop;
    uint64_t pinned_gid = slot->pinned_gid;
    slot->pinned_gid = 0;
    slot->box = NULL;
    tzr_lock_release(&tzr_anchors.lock);
    if (box != NULL && drop != NULL) drop(box);
    tzr_anchor_unpin_current(pinned_gid);
    tzr_lock_acquire(&tzr_anchors.lock);
    tzr_anchor_detached detached = tzr_anchor_finish_dying(idx, NULL);
    tzr_lock_release(&tzr_anchors.lock);
    tzr_anchor_free_detached(detached);
    return 0;
}

/* Retires the anchor of `token`: later reads are Stale, and its value is dropped now, or by the
 * end of the last borrow that holds it. `by_token` 0 is the drop of the owner, which leaves a
 * detached shared anchor alone; 1 is Anchor.release_shared, which releases only a detached one.
 * Returns whether it retired the anchor. */
static int32_t tzr_anchor_retire(int64_t token, int by_token) {
    if (token <= 0) return 0;
    uint32_t idx1 = (uint32_t)((uint64_t)token & TZR_ANCHOR_IDX_MASK);
    uint32_t gen = (uint32_t)(((uint64_t)token >> 24) & TZR_ANCHOR_IDX_MASK);
    uint32_t epoch = (uint32_t)(((uint64_t)token >> 48) & TZR_ANCHOR_EPOCH_MAX);
    if (idx1 == 0 || gen == 0 || epoch == 0) return 0;
    uint32_t idx = idx1 - 1u;

    tzr_lock_acquire(&tzr_anchors.lock);
    if (epoch != tzr_anchors.epoch || idx >= tzr_anchors.slot_count) {
        tzr_lock_release(&tzr_anchors.lock);
        return 0;
    }
    tzr_anchor_slot *slot = tzr_anchor_at(idx);
    if (slot->state != TZR_ANCHOR_LIVE || slot->generation != gen) {
        tzr_lock_release(&tzr_anchors.lock);
        return 0;
    }
    if (by_token ? (slot->owner != 0 || !slot->detached) : slot->detached) {
        tzr_lock_release(&tzr_anchors.lock);
        return 0;
    }
    if (slot->generation < tzr_anchor_gen_max) {
        slot->generation++;
    } else {
        slot->generation = 0;
        slot->retired = 1;
    }
    slot->state = TZR_ANCHOR_DYING;
    tzr_anchors.live--;
    if (slot->owner == 0) {
        tzr_lock_release(&tzr_anchors.lock);
        if (atomic_fetch_sub_explicit(&slot->readers, 1u, memory_order_acq_rel) == 1u) {
            tzr_anchor_drop_shared(idx, slot);
        }
        return 1;
    }
    if (atomic_load_explicit(&slot->readers, memory_order_relaxed) > 0 || slot->writer != 0) {
        /* Keep pinned_gid on the DYING slot until tsuzuri_tz_anchor_end finishes dropping box. */
        tzr_lock_release(&tzr_anchors.lock);
        return 1;
    }
    void *box = slot->box;
    void (*drop)(void *) = slot->drop;
    uint64_t pinned_gid = slot->pinned_gid;
    slot->pinned_gid = 0;
    slot->box = NULL;
    tzr_lock_release(&tzr_anchors.lock);
    if (box != NULL && drop != NULL) drop(box);
    tzr_anchor_unpin_current(pinned_gid);
    tzr_lock_acquire(&tzr_anchors.lock);
    tzr_anchor_detached detached = tzr_anchor_finish_dying(idx, NULL);
    tzr_lock_release(&tzr_anchors.lock);
    tzr_anchor_free_detached(detached);
    return 1;
}

TZR_API void tsuzuri_tz_anchor_release(int64_t token) { (void)tzr_anchor_retire(token, 0); }

/* Anchor.release_shared: 1 when `token` named a detached shared anchor, which it retires. */
TZR_API int32_t tsuzuri_tz_anchor_release_shared(int64_t token) { return tzr_anchor_retire(token, 1); }

/* Anchor.detach_shared: the owner gives the shared anchor of `token` up; its drop then leaves the
 * value, which stays until Anchor.release_shared names the token. */
TZR_API void tsuzuri_tz_anchor_detach(int64_t token) {
    if (token <= 0) return;
    uint32_t idx1 = (uint32_t)((uint64_t)token & TZR_ANCHOR_IDX_MASK);
    uint32_t gen = (uint32_t)(((uint64_t)token >> 24) & TZR_ANCHOR_IDX_MASK);
    uint32_t epoch = (uint32_t)(((uint64_t)token >> 48) & TZR_ANCHOR_EPOCH_MAX);
    if (idx1 == 0 || gen == 0 || epoch == 0) return;
    uint32_t idx = idx1 - 1u;
    tzr_lock_acquire(&tzr_anchors.lock);
    if (epoch == tzr_anchors.epoch && idx < tzr_anchors.slot_count) {
        tzr_anchor_slot *slot = tzr_anchor_at(idx);
        if (slot->state == TZR_ANCHOR_LIVE && slot->generation == gen && slot->owner == 0) slot->detached = 1;
    }
    tzr_lock_release(&tzr_anchors.lock);
}
