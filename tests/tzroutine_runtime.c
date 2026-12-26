/* Tests of the tzroutine runtime (TZ01), run by tests/tzroutine_runtime.mjs. By hand:
 * clang -std=c11 -Wall -Wextra -Werror -O2 -pthread tests/tzroutine_runtime.c -o t && ./t [case]
 * (on Windows: --target=x86_64-pc-windows-msvc -fuse-ld=lld instead of -pthread). */
#if defined(_WIN32)
/* The Windows netpoller is in the unit when net.c is (TZ08 Phase 3): its sockets come first. */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdint.h>
#define TZ_NET_WINSOCK 1
static HANDLE hires_hook_create_timer(void);
static HANDLE hires_hook_create_event(void);
static BOOL hires_hook_set_timer(HANDLE timer, const LARGE_INTEGER *due);
static DWORD hires_hook_wait_single(HANDLE handle);
static DWORD hires_hook_wait_multiple(DWORD count, const HANDLE *handles);
static BOOL hires_hook_close_handle(HANDLE handle);
static void hires_hook_cond_wait(CONDITION_VARIABLE *c, SRWLOCK *m, int64_t ns);
#define TZR_HIRES_CREATE_TIMER() hires_hook_create_timer()
#define TZR_HIRES_CREATE_EVENT() hires_hook_create_event()
#define TZR_HIRES_SET_TIMER(timer, due) hires_hook_set_timer((timer), (due))
#define TZR_HIRES_WAIT_SINGLE(handle) hires_hook_wait_single(handle)
#define TZR_HIRES_WAIT_MULTIPLE(count, handles) hires_hook_wait_multiple((count), (handles))
#define TZR_HIRES_CLOSE_HANDLE(handle) hires_hook_close_handle(handle)
#define TZR_HIRES_COND_WAIT(c, m, ns) hires_hook_cond_wait((c), (m), (ns))
#endif
/* TZ10: a test pauses sysmon's kick between its read of the gate and its signal. */
static void urgent_kick_pause(void) __attribute__((unused));
#define TZR_KICK_PAUSE() urgent_kick_pause()
/* GC19: a test pauses tzr_injectglist after pushing to the ring, before tzr_wakep. */
static void gc19_inject_pause(void) __attribute__((unused));
#define TZR_INJECT_PAUSE() gc19_inject_pause()
/* TZ16: every build lists its Ms (tzr_sched.allm), so that a failed check can print them. */
#define TZR_TEST_INTROSPECTION 1
#include "../src/runtime/tzroutine.c"

#undef NDEBUG
#include <assert.h>
#include <fenv.h>
#if !defined(_WIN32)
#include <signal.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/wait.h>
#endif

#define CHECK(cond)                                                              \
    do {                                                                         \
        if (!(cond)) {                                                           \
            fprintf(stderr, "%s:%d: check failed: %s\n", __FILE__, __LINE__, #cond); \
            exit(1);                                                             \
        }                                                                        \
    } while (0)

/* A check of how a child ended, which prints how it did end (TZ16): the exit code alone tells an
 * overflow from another crash and from an exit. `status` is evaluated once. */
static int overflowed(int status);
static int exited_with(int status, int code);
static void print_status(int status);
#define CHECK_STATUS(passes, text, status)                                         \
    do {                                                                         \
        if (!(passes)) {                                                         \
            fprintf(stderr, "%s:%d: check failed: %s: the child ended with ", __FILE__, __LINE__, text); \
            print_status(status);                                                \
            fprintf(stderr, "\n");                                               \
            exit(1);                                                             \
        }                                                                        \
    } while (0)
#define CHECK_OVERFLOWED(status)                                                 \
    do {                                                                         \
        int child_status = (status);                                             \
        CHECK_STATUS(overflowed(child_status), "overflowed(" #status ")", child_status); \
    } while (0)
#define CHECK_EXITED(status, code)                                               \
    do {                                                                         \
        int child_status = (status);                                             \
        CHECK_STATUS(exited_with(child_status, (code)), "exited_with(" #status ", " #code ")", child_status); \
    } while (0)

static double seconds(void) { return (double)tzr_nanotime() / 1e9; }

/* TZ16: the scheduler's state, for a check of it that failed: the counts, every P, and every M with
 * where it waits. The fields of an M and a P belong to their threads, so this reads them as they
 * are at this moment, without ThreadSanitizer's instrumentation; the lists are read under
 * tzr_sched.lock. It runs only when a check has failed already, just before the test exits: a
 * value may be one step old, and it follows no pointer that may be freed (an M and a P never are;
 * a G is, so `curg` is printed as an address). A build with TZR_ASYNC lists an M once its thread
 * runs, the others from its creation: `mcount` minus the listed ones have not started. */
static const char *scheduler_p_name(tzr_p *p, char *buffer, size_t size) {
    if (p == NULL) return "-";
    snprintf(buffer, size, "P%d", p->id);
    return buffer;
}
#if defined(__clang__) || defined(__GNUC__)
__attribute__((no_sanitize("thread")))
#endif
static void dump_scheduler(const char *when) {
    static const char *const status[] = {"running", "syscall", "idle"};
    fprintf(stderr, "scheduler %s: nmspinning=%d npidle=%d npwait=%d npwait_urgent=%d nmsys=%d runq_size=%lld ngoroutines=%lld nprocs=%d\n",
            when, atomic_load(&tzr_sched.nmspinning), atomic_load(&tzr_sched.npidle), atomic_load(&tzr_sched.npwait),
            atomic_load(&tzr_sched.npwait_urgent), atomic_load(&tzr_sched.nmsys), (long long)atomic_load(&tzr_sched.runq_size),
            (long long)atomic_load(&tzr_sched.ngoroutines), tzr_sched.nprocs);
    fflush(stderr); /* before the lock: a scheduler that holds it for ever still shows the counts */
    tzr_mutex_lock(&tzr_sched.lock);
    fprintf(stderr, "  mcount=%d nmidle=%d nmlocked=%d npseudo_running=%d npseudo_parked=%d\n", tzr_sched.mcount,
            tzr_sched.nmidle, tzr_sched.nmlocked, tzr_sched.npseudo_running, tzr_sched.npseudo_parked);
    for (int i = 0; i < tzr_sched.nprocs; i++) {
        tzr_p *p = tzr_sched.allp[i];
        int state = atomic_load(&p->status), listed = 0;
        for (tzr_p *idle = tzr_sched.pidle; idle; idle = idle->link) listed |= idle == p;
        fprintf(stderr, "  P%d: status=%s%s runq=%u runnext=%d runm=%p schedtick=%u syscall_tick=%u preempt=%d\n", p->id,
                state >= 0 && state < 3 ? status[state] : "?", listed ? " (in pidle)" : "",
                (unsigned)(atomic_load(&p->tail) - atomic_load(&p->head)), atomic_load(&p->runnext) != NULL,
                (void *)atomic_load(&p->runm), (unsigned)atomic_load(&p->schedtick), (unsigned)atomic_load(&p->syscall_tick),
                atomic_load(&p->preempt));
    }
    int listed = 0;
    for (tzr_m *m = atomic_load(&tzr_sched.allm); m; m = atomic_load(&m->all_next)) {
        const char *where = "no list";
        for (tzr_m *idle = tzr_sched.midle; idle; idle = idle->link) if (idle == m) where = "midle";
        for (tzr_m *waiter = tzr_sched.pwait; waiter; waiter = waiter->link) if (waiter == m) where = "pwait";
        char p[16], nextp[16], oldp[16];
        fprintf(stderr, "  M %p: spinning=%d p=%s nextp=%s oldp=%s curg=%p park.set=%d syscall_depth=%d %s\n", (void *)m,
                m->spinning, scheduler_p_name(m->p, p, sizeof p), scheduler_p_name(m->nextp, nextp, sizeof nextp),
                scheduler_p_name(m->oldp, oldp, sizeof oldp), (void *)m->curg, m->park.set,
                m->syscall_depth, where);
        listed++;
    }
    fprintf(stderr, "  Ms listed: %d of mcount %d\n", listed, tzr_sched.mcount);
    tzr_mutex_unlock(&tzr_sched.lock);
    fflush(stderr);
}

static tzr_chan *chan_make(int64_t elem, int64_t cap) {
    tzr_chan *c = calloc(1, sizeof(tzr_chan) + (size_t)(elem * cap));
    tsuzuri_tz_chan_init(c, elem, cap);
    return c;
}

static void join(void *scope) { CHECK(tsuzuri_tz_scope_leave(scope) == 0); }

/* 1. spawn many */
static _Atomic int64_t counter;
static void incr(void *env) {
    atomic_fetch_add(&counter, (int64_t)(intptr_t)env);
}
static void test_spawn(void) {
    void *scope = tsuzuri_tz_scope_enter();
    double t = seconds();
    for (int i = 0; i < 100000; i++) tsuzuri_tz_go(incr, (void *)(intptr_t)1);
    join(scope);
    CHECK(atomic_load(&counter) == 100000);
    printf("spawn: 100000 tzroutines in %.3f s\n", seconds() - t);
}

/* 2. nested spawn: a tree of 2^15 routines */
static void tree(void *env) {
    intptr_t depth = (intptr_t)env;
    atomic_fetch_add(&counter, 1);
    if (depth > 0) {
        tsuzuri_tz_go(tree, (void *)(depth - 1));
        tsuzuri_tz_go(tree, (void *)(depth - 1));
    }
}
static void test_tree(void) {
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(tree, (void *)(intptr_t)14);
    join(scope);
    CHECK(atomic_load(&counter) == (1 << 15) - 1);
    printf("tree: %lld routines\n", (long long)atomic_load(&counter));
}

/* 3. unbuffered ping-pong */
typedef struct { tzr_chan *ping, *pong; int64_t rounds; } pingpong;
static void ponger(void *env) {
    pingpong *pp = env;
    for (int64_t i = 0; i < pp->rounds; i++) {
        int64_t v;
        CHECK(tsuzuri_tz_chan_recv(pp->ping, &v, 1) == TZR_OK);
        v++;
        CHECK(tsuzuri_tz_chan_send(pp->pong, &v, 1) == TZR_OK);
    }
}
static void pinger(void *env) {
    pingpong *pp = env;
    for (int64_t i = 0; i < pp->rounds; i++) {
        int64_t v = i, w;
        CHECK(tsuzuri_tz_chan_send(pp->ping, &v, 1) == TZR_OK);
        CHECK(tsuzuri_tz_chan_recv(pp->pong, &w, 1) == TZR_OK);
        CHECK(w == i + 1);
    }
}
static void test_pingpong(int64_t rounds, int main_thread) {
    pingpong pp = {chan_make(8, 0), chan_make(8, 0), rounds};
    void *scope = tsuzuri_tz_scope_enter();
    double t = seconds();
    tsuzuri_tz_go(ponger, &pp);
    if (main_thread) pinger(&pp);
    else tsuzuri_tz_go(pinger, &pp);
    join(scope);
    double e = seconds() - t;
    printf("pingpong(%s): %lld round trips, %.0f ns each\n", main_thread ? "main" : "routines", (long long)rounds, e * 1e9 / (double)rounds);
    free(pp.ping);
    free(pp.pong);
}

/* 4. MPMC buffered */
typedef struct { tzr_chan *c; int64_t count; _Atomic int64_t *sum; tzr_chan *done; } mpmc;
static void producer(void *env) {
    mpmc *m = env;
    for (int64_t i = 1; i <= m->count; i++) CHECK(tsuzuri_tz_chan_send(m->c, &i, 1) == TZR_OK);
    int64_t one = 1;
    CHECK(tsuzuri_tz_chan_send(m->done, &one, 1) == TZR_OK);
}
static void consumer(void *env) {
    mpmc *m = env;
    int64_t v, local = 0;
    while (tsuzuri_tz_chan_recv(m->c, &v, 1) == TZR_OK) local += v;
    atomic_fetch_add(m->sum, local);
}
static void closer(void *env) {
    mpmc *m = env;
    int64_t v;
    for (int i = 0; i < 4; i++) CHECK(tsuzuri_tz_chan_recv(m->done, &v, 1) == TZR_OK);
    CHECK(tsuzuri_tz_chan_close(m->c) == TZR_OK);
    CHECK(tsuzuri_tz_chan_close(m->c) == TZR_CLOSED);
}
static void test_mpmc(int64_t cap) {
    _Atomic int64_t sum = 0;
    mpmc m = {chan_make(8, cap), 50000, &sum, chan_make(8, 4)};
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 4; i++) tsuzuri_tz_go(producer, &m);
    for (int i = 0; i < 4; i++) tsuzuri_tz_go(consumer, &m);
    tsuzuri_tz_go(closer, &m);
    join(scope);
    CHECK(atomic_load(&sum) == 4 * (50000LL * 50001LL / 2));
    int64_t v;
    CHECK(tsuzuri_tz_chan_recv(m.c, &v, 1) == TZR_CLOSED);
    CHECK(tsuzuri_tz_chan_send(m.c, &v, 1) == TZR_CLOSED);
    printf("mpmc(cap %lld): ok\n", (long long)cap);
    free(m.c);
    free(m.done);
}

/* 5. select fairness and default */
static void feeder(void *env) {
    tzr_chan *c = env;
    int64_t v = 1;
    for (;;) {
        if (tsuzuri_tz_chan_send(c, &v, 1) != TZR_OK) return;
    }
}
static void test_select(void) {
    tzr_chan *a = chan_make(8, 0), *b = chan_make(8, 0), *quit = chan_make(8, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(feeder, a);
    tsuzuri_tz_go(feeder, b);
    int64_t hits[2] = {0, 0};
    for (int i = 0; i < 20000; i++) {
        /* both cases ready at each choice: a feeder waits in each send queue */
        for (;;) {
            tzr_lock_acquire(&a->lock);
            int ready_a = a->sendq.first != NULL;
            tzr_lock_release(&a->lock);
            tzr_lock_acquire(&b->lock);
            int ready_b = b->sendq.first != NULL;
            tzr_lock_release(&b->lock);
            if (ready_a && ready_b) break;
            tsuzuri_tz_yield();
        }
        int64_t va = 0, vb = 0;
        tzr_scase cases[2] = {{.c = a, .elem = &va}, {.c = b, .elem = &vb}};
        int32_t ok;
        int64_t k = tsuzuri_tz_select(cases, 2, 1, &ok);
        CHECK(k == 0 || k == 1);
        CHECK(ok == 1);
        hits[k]++;
    }
    /* both feeders are always ready eventually; the choice must not starve either */
    CHECK(hits[0] > 4000 && hits[1] > 4000);
    /* default: nothing is ready on quit */
    int64_t q;
    tzr_scase none[1] = {{.c = quit, .elem = &q}};
    int32_t ok;
    CHECK(tsuzuri_tz_select(none, 1, 0, &ok) == -1);
    tsuzuri_tz_chan_close(a);
    tsuzuri_tz_chan_close(b);
    /* drain the feeders: they get CLOSED from their blocked send and return */
    join(scope);
    /* a closed channel is ready for receive with ok = 0 */
    int64_t v;
    tzr_scase closed[2] = {{.c = quit, .elem = &q}, {.c = a, .elem = &v}};
    CHECK(tsuzuri_tz_select(closed, 2, 1, &ok) == 1 && ok == 0);
    printf("select: a=%lld b=%lld\n", (long long)hits[0], (long long)hits[1]);
    free(a);
    free(b);
    free(quit);
}

/* 6. select send + recv waiting together, many rounds across routines */
typedef struct { tzr_chan *in, *out, *stop; int64_t n; } relay;
static void relayer(void *env) {
    relay *r = env;
    int64_t got = 0;
    for (;;) {
        int64_t v = 0, s = 0;
        tzr_scase cases[2] = {{.c = r->in, .elem = &v}, {.c = r->stop, .elem = &s}};
        int32_t ok;
        int64_t k = tsuzuri_tz_select(cases, 2, 1, &ok);
        if (k == 1) break;
        CHECK(ok);
        tzr_scase out[1] = {{.c = r->out, .elem = &v, .send = 1}};
        CHECK(tsuzuri_tz_select(out, 1, 1, &ok) == 0 && ok);
        got++;
    }
    CHECK(got == r->n);
}
static void test_relay(void) {
    relay r = {chan_make(8, 0), chan_make(8, 0), chan_make(8, 0), 100000};
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(relayer, &r);
    for (int64_t i = 0; i < r.n; i++) {
        int64_t v = i, w;
        CHECK(tsuzuri_tz_chan_send(r.in, &v, 1) == TZR_OK);
        CHECK(tsuzuri_tz_chan_recv(r.out, &w, 1) == TZR_OK && w == i);
    }
    CHECK(tsuzuri_tz_chan_close(r.stop) == TZR_OK);
    join(scope);
    printf("relay: ok\n");
    free(r.in);
    free(r.out);
    free(r.stop);
}

/* 7. mutex */
static _Atomic uint64_t mutex_word;
static int64_t plain;
static void locker(void *env) {
    (void)env;
    for (int i = 0; i < 20000; i++) {
        CHECK(tsuzuri_tz_mutex_lock(&mutex_word) == 0);
        plain++;
        if (i % 1000 == 0) tsuzuri_tz_yield();
        tsuzuri_tz_mutex_unlock(&mutex_word);
    }
}
static void test_mutex(void) {
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 16; i++) tsuzuri_tz_go(locker, NULL);
    join(scope);
    CHECK(plain == 16 * 20000);
    printf("mutex: ok\n");
}

/* 8. waitgroup */
static _Atomic uint64_t wg;
static void wg_worker(void *env) {
    atomic_fetch_add(&counter, (int64_t)(intptr_t)env);
    CHECK(tsuzuri_tz_waitgroup_add(&wg, -1) == 0);
}
static void wg_waiter(void *env) {
    (void)env;
    CHECK(tsuzuri_tz_waitgroup_wait(&wg) == 0);
    CHECK(atomic_load(&counter) == 1000);
}
static void test_waitgroup(void) {
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    CHECK(tsuzuri_tz_waitgroup_add(&wg, 1000) == 0);
    for (int i = 0; i < 3; i++) tsuzuri_tz_go(wg_waiter, NULL);
    for (int i = 0; i < 1000; i++) tsuzuri_tz_go(wg_worker, (void *)(intptr_t)1);
    CHECK(tsuzuri_tz_waitgroup_wait(&wg) == 0);
    CHECK(atomic_load(&counter) == 1000);
    join(scope);
    CHECK(tsuzuri_tz_waitgroup_add(&wg, -1) == 1); /* negative counter */
    atomic_store(&wg, 0);
    printf("waitgroup: ok\n");
}

/* 9. sleep */
static void sleeper(void *env) {
    CHECK(tsuzuri_tz_sleep((int64_t)(intptr_t)env) == 0);
    atomic_fetch_add(&counter, 1);
}
static void test_sleep(void) {
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    double t = seconds();
    for (int i = 0; i < 2000; i++) tsuzuri_tz_go(sleeper, (void *)(intptr_t)20000000);
    join(scope);
    double e = seconds() - t;
    CHECK(atomic_load(&counter) == 2000);
    CHECK(e >= 0.020);
    printf("sleep: 2000 x 20 ms in %.3f s\n", e);
}

/* 10. external threads (pseudo-Gs) each with their own scope */
static void *external(void *arg) {
    (void)arg;
    test_pingpong(20000, 1);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 1000; i++) tsuzuri_tz_go(incr, (void *)(intptr_t)1);
    join(scope);
    return NULL;
}
#if defined(_WIN32)
static DWORD WINAPI external_thread(LPVOID arg) {
    external(arg);
    return 0;
}
/* A host thread that registers and then runs fibers keeps its pseudo-G, which is the thread's: the
 * fiber where it registered can go away, the thread calls in from another one, and the pseudo-G goes
 * when the thread ends (the TLS callback). */
static void *fiber_registered;
static VOID CALLBACK fiber_other(LPVOID arg) {
    (void)arg;
    DeleteFiber(fiber_registered);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 100; i++) tsuzuri_tz_go(incr, (void *)(intptr_t)1);
    join(scope);
    ExitThread(0);
}
static DWORD WINAPI fiber_thread(LPVOID arg) {
    (void)arg;
    (void)tsuzuri_tz_count(); /* registers this thread */
    (void)tzr_current();
    fiber_registered = ConvertThreadToFiber(NULL);
    CHECK(fiber_registered != NULL);
    void *other = CreateFiber(0, fiber_other, NULL);
    CHECK(other != NULL);
    SwitchToFiber(other);
    return 1; /* not reached: the other fiber ends the thread */
}
static int pseudo_running(void) {
    tzr_mutex_lock(&tzr_sched.lock);
    int n = tzr_sched.npseudo_running;
    tzr_mutex_unlock(&tzr_sched.lock);
    return n;
}
#endif
static void test_external(void) {
    atomic_store(&counter, 0);
#if defined(_WIN32)
    HANDLE t[4];
    for (int i = 0; i < 4; i++) CHECK((t[i] = CreateThread(NULL, 0, external_thread, NULL, 0, NULL)) != NULL);
    for (int i = 0; i < 4; i++) CHECK(WaitForSingleObject(t[i], INFINITE) == WAIT_OBJECT_0 && CloseHandle(t[i]));
    int before = pseudo_running();
    HANDLE f = CreateThread(NULL, 0, fiber_thread, NULL, 0, NULL);
    CHECK(f != NULL && WaitForSingleObject(f, INFINITE) == WAIT_OBJECT_0 && CloseHandle(f));
    CHECK(pseudo_running() == before); /* the ended thread's pseudo-G is gone */
    atomic_fetch_sub(&counter, 100);
#else
    pthread_t t[4];
    for (int i = 0; i < 4; i++) pthread_create(&t[i], NULL, external, NULL);
    for (int i = 0; i < 4; i++) pthread_join(t[i], NULL);
#endif
    CHECK(atomic_load(&counter) == 4000);
    printf("external threads: ok\n");
}

/* 11. deep recursion on a routine stack. The frame size depends on the compiler and the sanitizer,
 * so it is measured and the depth is chosen from a number of bytes. */
static uintptr_t deep_pad[2];
static int64_t deep(int64_t n) {
    volatile char pad[512];
    pad[n % 512] = (char)n; /* an index the compiler cannot know keeps the whole array */
    if (n < 2) deep_pad[n] = (uintptr_t)&pad[0];
    if (n == 0) return 0;
    return deep(n - 1) + 1 + (pad[n % 512] != (char)n);
}
static int64_t depth_for(int64_t bytes) {
    deep(1);
    uintptr_t frame = deep_pad[1] > deep_pad[0] ? deep_pad[1] - deep_pad[0] : deep_pad[0] - deep_pad[1];
    return bytes / (int64_t)(frame ? frame : 512);
}
static void deep_routine(void *env) { CHECK(deep((int64_t)(intptr_t)env) == (int64_t)(intptr_t)env); }
static void test_deep(void) {
    void *scope = tsuzuri_tz_scope_enter();
    int64_t depth = depth_for(900 * 1024); /* 900 KiB of the default 1 MiB stack */
    tsuzuri_tz_go(deep_routine, (void *)(intptr_t)depth);
    join(scope);
    printf("deep recursion: %lld frames: ok\n", (long long)depth);
}

/* 12. deadlock: main waits on a channel nobody sends on (run in a child) */
static void blocked(void *env) {
    int64_t v;
    tsuzuri_tz_chan_recv(env, &v, 1);
}
static const char *self_path;
#if defined(_WIN32)
/* On Windows a stack overflow ends a child with STATUS_STACK_OVERFLOW (the reason is not reported:
 * stack.c is Unix only); any other crash is not an overflow. */
static int overflowed(int status) { return (DWORD)status == (DWORD)STATUS_STACK_OVERFLOW; }
static int exited_with(int status, int code) { return status == code; }
/* The process exit code: an NTSTATUS for a child that an exception ended (TZ16). */
static void print_status(int status) { fprintf(stderr, "exit code 0x%08lX", (unsigned long)(DWORD)status); }
/* A fresh process with TSUZURI_TZROUTINE_STACK_KIB set to stack_kib (NULL: inherited). */
static int run_child_with(const char *name, const char *stack_kib) {
    fflush(stdout);
    static const char variable[] = "TSUZURI_TZROUTINE_STACK_KIB";
    char self[MAX_PATH + 1], command[2 * MAX_PATH + 64], previous[64];
    DWORD length = GetModuleFileNameA(NULL, self, sizeof self);
    CHECK(length > 0 && length < sizeof self);
    snprintf(command, sizeof command, "\"%s\" %s", self, name);
    DWORD had = GetEnvironmentVariableA(variable, previous, sizeof previous);
    CHECK(had < sizeof previous);
    if (stack_kib) CHECK(SetEnvironmentVariableA(variable, stack_kib));
    STARTUPINFOA startup = {.cb = sizeof startup};
    PROCESS_INFORMATION process;
    CHECK(CreateProcessA(self, command, NULL, NULL, FALSE, 0, NULL, NULL, &startup, &process));
    if (stack_kib) CHECK(SetEnvironmentVariableA(variable, had ? previous : NULL));
    CHECK(WaitForSingleObject(process.hProcess, INFINITE) == WAIT_OBJECT_0);
    DWORD code;
    CHECK(GetExitCodeProcess(process.hProcess, &code));
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    return (int)code;
}
static int run_child(const char *name) { return run_child_with(name, NULL); }
#else
/* A stack overflow ends a child by SIGSEGV or SIGBUS, or by SIGABRT after the report of stack.c. */
static int overflowed(int status) {
    return WIFSIGNALED(status) && (WTERMSIG(status) == SIGSEGV || WTERMSIG(status) == SIGBUS || WTERMSIG(status) == SIGABRT);
}
static int exited_with(int status, int code) { return WIFEXITED(status) && WEXITSTATUS(status) == code; }
static void print_status(int status) {
    if (WIFSIGNALED(status)) fprintf(stderr, "signal %d", WTERMSIG(status));
    else if (WIFEXITED(status)) fprintf(stderr, "exit code %d", WEXITSTATUS(status));
    else fprintf(stderr, "wait status 0x%x", (unsigned)status);
}
/* A fresh process (fork would copy a process whose scheduler threads do not exist in the child). */
static int run_child(const char *name) {
    fflush(stdout);
    pid_t pid = fork();
    if (pid == 0) {
        execl(self_path, self_path, name, (char *)NULL);
        _exit(127);
    }
    int status;
    waitpid(pid, &status, 0);
    return status;
}
#endif
static void deadlock_body(void) {
    tzr_chan *c = chan_make(8, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(blocked, c);
    tsuzuri_tz_go(blocked, c);
    int64_t v;
    int32_t r = tsuzuri_tz_chan_recv(c, &v, 1);
    _exit(r == TZR_DEADLOCK ? 42 : 1);
    (void)scope;
}
static void deadlock_scope_body(void) {
    tzr_chan *c = chan_make(8, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(blocked, c);
    _exit(tsuzuri_tz_scope_leave(scope) == 1 ? 43 : 1);
}
static void overflow_routine(void *env) { (void)env; deep(1 << 20); }
static void overflow_body(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(overflow_routine, NULL);
    join(scope);
}
static void small_overflow_body(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_spawn_sized(overflow_routine, NULL, 36 * 1024);
    join(scope);
}
/* GB08: an unprobed 64 KiB C frame near the bottom of a Class 1 (128 KiB) stack must hit the
 * guard page instead of jumping over a 16 KiB guard into another tzroutine's stack. */
static unsigned char *volatile gb08_frame_address;
static TZR_NOINLINE void gb08_unprobed_frame(void) {
    unsigned char buffer[64 * 1024];
    gb08_frame_address = buffer;
    gb08_frame_address[0] = 1;
}
static _Atomic int gb08_waiter_started;
static void gb08_medium_waiter(void *env) {
    atomic_store_explicit(&gb08_waiter_started, 1, memory_order_release);
    int64_t v;
    (void)tsuzuri_tz_chan_recv(env, &v, 1);
}
static void gb08_medium_jump_routine(void *env) {
    unsigned char used[120 * 1024];
    gb08_frame_address = used;
    for (size_t i = sizeof used; i > 0; i -= 4096) gb08_frame_address[i - 1] = 1;
    gb08_unprobed_frame();
    tsuzuri_tz_chan_close(env);
}
static void medium_jump_body(void) {
    tzr_chan *c = chan_make(8, 0);
    atomic_store_explicit(&gb08_waiter_started, 0, memory_order_relaxed);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_spawn_sized(gb08_medium_waiter, c, 128 * 1024);
    while (!atomic_load_explicit(&gb08_waiter_started, memory_order_acquire)) tzr_os_yield();
    tsuzuri_tz_spawn_sized(gb08_medium_jump_routine, c, 128 * 1024);
    join(scope);
    _exit(0);
}
/* 14. TSUZURI_TZROUTINE_STACK_KIB sizes the stacks (a child per setting) */
static void stack_body(int64_t kib) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(deep_routine, (void *)(intptr_t)depth_for(kib * 1024));
    join(scope);
}
static void small_override_body(int64_t kib) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_spawn_sized(deep_routine, (void *)(intptr_t)depth_for(kib * 1024), 36 * 1024);
    join(scope);
}
#if defined(_WIN32)
/* TZ16: as on a machine whose exception CONTEXT has the extended state of AMX (11,567 bytes on the
 * runners that showed it). Every G's fiber then has the guarantee for its overflow: a 64 KiB stack
 * still runs 24 KiB of frames, and its overflow ends the process as a stack overflow. */
static void guarantee_routine(void *env) {
    ULONG guarantee = 0;
    CHECK(SetThreadStackGuarantee(&guarantee) && guarantee == tzr_guarantee_for_context(11567));
    deep_routine(env);
}
static void guarantee_body(int64_t kib) {
    tzr_start();
    tzr_fiber_guarantee = tzr_guarantee_for_context(11567); /* before the first fiber */
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(guarantee_routine, (void *)(intptr_t)depth_for(kib * 1024));
    join(scope);
}
static void small_guarantee_body(int64_t kib) {
    tzr_start();
    tzr_fiber_guarantee = tzr_guarantee_for_context(11567); /* Class 0 adds guarantee to its reserve */
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_spawn_sized(guarantee_routine, (void *)(intptr_t)depth_for(kib * 1024), 36 * 1024);
    join(scope);
}
#endif
#if !defined(_WIN32)
static int run_child_with(const char *name, const char *stack_kib) {
    fflush(stdout);
    pid_t pid = fork();
    if (pid == 0) {
        if (stack_kib) setenv("TSUZURI_TZROUTINE_STACK_KIB", stack_kib, 1);
        execl(self_path, self_path, name, (char *)NULL);
        _exit(127);
    }
    int status;
    waitpid(pid, &status, 0);
    return status;
}
#endif
#if defined(_WIN32) && (defined(_M_X64) || defined(__x86_64__))
/* TZ16: what the OS puts on a tzroutine's stack to deliver an exception depends on the processor's
 * extended state, so the log of a run says which state the machine has and how large a CONTEXT with
 * it is (the call fails with the size that it needs). */
static void print_xstate(void) {
    DWORD length = 0;
    (void)InitializeContext(NULL, CONTEXT_ALL | CONTEXT_XSTATE, NULL, &length);
    printf("stack sizes: XState features 0x%llx, a CONTEXT with them takes %lu bytes\n",
           (unsigned long long)GetEnabledXStateFeatures(), (unsigned long)length);
}
#else
static void print_xstate(void) {}
#endif
static void test_stack_size(void) {
    print_xstate();
    int s = run_child_with("child-deep-100", "64"); /* 100 KiB of frames on a 64 KiB stack */
    CHECK_OVERFLOWED(s);
    s = run_child_with("child-deep-3500", "4096"); /* 3.5 MiB on a 4 MiB stack */
    CHECK_EXITED(s, 0);
    s = run_child_with("child-deep-3500", NULL); /* the default 1 MiB is too small for it */
    CHECK_OVERFLOWED(s);
    const char *invalid[] = {"0", "abc", "2000000", "64k", ""};
    for (int i = 0; i < 5; i++) {
        s = run_child_with("child-deep-900", invalid[i]); /* each is ignored: the default 1 MiB */
        CHECK_EXITED(s, 0);
    }
#if defined(_WIN32)
    /* TZ16: no guarantee while the exception's CONTEXT fits a page (3,247 bytes with AVX-512), and
     * the CONTEXT and one page more, in whole pages, when it does not */
    CHECK(tzr_guarantee_for_context(3247) == 0 && tzr_guarantee_for_context(4096) == 0);
    CHECK(tzr_guarantee_for_context(4097) == 3 * 4096 && tzr_guarantee_for_context(11567) == 4 * 4096);
    s = run_child_with("child-guarantee-fits", "64");
    CHECK_EXITED(s, 0);
    s = run_child_with("child-guarantee-overflow", "64");
    CHECK_OVERFLOWED(s);
    s = run_child_with("child-small-guarantee-fits", NULL);
    CHECK_EXITED(s, 0);
    s = run_child_with("child-small-guarantee-overflow", NULL);
    CHECK_OVERFLOWED(s);
#endif
    /* PM13: Class 0 guard catches overflow, and TSUZURI_TZROUTINE_STACK_KIB overrides sized spawns. */
    s = run_child_with("child-small-overflow", NULL);
    CHECK_OVERFLOWED(s);
    s = run_child_with("child-small-override-3500", "4096");
    CHECK_EXITED(s, 0);
    printf("stack sizes: ok\n");
}

/* PM13: tiered stack size classes, 2 MiB POSIX slabs / per-class caches, zero steady-state
 * mmap/munmap during 100k churn, 10,000 idle Class 0 routines, and 256 KiB frame on Class 2. */
typedef struct {
    tzr_chan *hold;
    _Atomic int64_t *ready;
    _Atomic int64_t *done;
} tiered_idle_ctx;

static void tiered_class_probe(void *env) {
    int expected = (int)(intptr_t)env;
    tzr_g *g = tzr_current();
    CHECK((int)g->stack_class == expected);
    if (expected == TZR_CLASS_SMALL) {
#if defined(_WIN32)
        if (!TZR_IS_SANITIZED) CHECK(g->stack_size <= 128 * 1024);
#else
        if (!TZR_IS_SANITIZED) CHECK(g->stack_size <= 64 * 1024);
#endif
    } else if (expected == TZR_CLASS_MEDIUM) {
#if defined(_WIN32)
        if (!TZR_IS_SANITIZED) CHECK(g->stack_size >= 128 * 1024 && g->stack_size <= 256 * 1024);
#else
        if (!TZR_IS_SANITIZED) CHECK(g->stack_size >= 128 * 1024 && g->stack_size <= 192 * 1024);
#endif
    } else {
        CHECK(g->stack_size == tzr_sched.stack_size);
    }
}

static void tiered_big_frame_256k(void *env) {
    _Atomic int64_t *out = env;
    volatile unsigned char buf[256 * 1024];
    size_t skew = (size_t)((uintptr_t)out & 63u);
    for (size_t page = 0; page < sizeof buf; page += 4096) {
        buf[(page + skew) % sizeof buf] = (unsigned char)((page >> 12) + 1);
    }
    buf[0] = 17;
    buf[sizeof buf / 2] = 29;
    buf[sizeof buf - 1] = 43;
    atomic_fetch_add(out, (int64_t)(buf[0] + buf[sizeof buf / 2] + buf[sizeof buf - 1]));
}

static void tiered_idle_waiter(void *env) {
    tiered_idle_ctx *ctx = env;
    tzr_g *g = tzr_current();
    CHECK(g->stack_class == TZR_CLASS_SMALL);
    atomic_fetch_add(ctx->ready, 1);
    int64_t v = 0;
    (void)tsuzuri_tz_chan_recv(ctx->hold, &v, 1);
    atomic_fetch_add(ctx->done, 1);
}

static void test_tiered_stacks(void) {
    tzr_start();
    uint64_t c0_before = atomic_load(&tzr_sched.spawns_by_class[TZR_CLASS_SMALL]);
    uint64_t c1_before = atomic_load(&tzr_sched.spawns_by_class[TZR_CLASS_MEDIUM]);
    uint64_t c2_before = atomic_load(&tzr_sched.spawns_by_class[TZR_CLASS_DEFAULT]);

    size_t req_small = tzr_sched.class_usable[TZR_CLASS_SMALL] / 2;
    size_t req_med = tzr_sched.class_usable[TZR_CLASS_SMALL] + 16 * 1024;
    size_t req_def = tzr_sched.class_usable[TZR_CLASS_MEDIUM] + 16 * 1024;
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_spawn_sized(tiered_class_probe, (void *)(intptr_t)TZR_CLASS_SMALL, req_small);
    tsuzuri_tz_spawn_sized(tiered_class_probe, (void *)(intptr_t)TZR_CLASS_MEDIUM, req_med);
    tsuzuri_tz_spawn_sized(tiered_class_probe, (void *)(intptr_t)TZR_CLASS_DEFAULT, req_def);
    tsuzuri_tz_spawn(tiered_class_probe, (void *)(intptr_t)TZR_CLASS_DEFAULT);
    join(scope);

    CHECK(atomic_load(&tzr_sched.spawns_by_class[TZR_CLASS_SMALL]) == c0_before + 1);
    CHECK(atomic_load(&tzr_sched.spawns_by_class[TZR_CLASS_MEDIUM]) == c1_before + 1);
    CHECK(atomic_load(&tzr_sched.spawns_by_class[TZR_CLASS_DEFAULT]) >= c2_before + 2);

    /* A routine with a 256 KiB C stack frame runs safely on `tsuzuri_tz_spawn` (1 MiB fallback). */
    _Atomic int64_t big_sum = 0;
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 8; i++) tsuzuri_tz_spawn(tiered_big_frame_256k, &big_sum);
    join(scope);
    CHECK(atomic_load(&big_sum) == 8 * (17 + 29 + 43));

    /* Churn: hold `warm_n` simultaneous Class 0 routines once so >= 500 Gs populate the global
     * Class 0 pool beyond TZR_LOCAL_CACHE, then run 100,000 Class 0 spawns in 200 waves of 500
     * with zero new stack mappings or unmappings in steady state. */
    const int warm_n = 512 + TZR_LOCAL_CACHE;
    tzr_chan *warm_ch = chan_make(8, 0);
    _Atomic int64_t warm_ready = 0, warm_done = 0;
    tiered_idle_ctx warm_ctx = {warm_ch, &warm_ready, &warm_done};
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < warm_n; i++) tsuzuri_tz_spawn_sized(tiered_idle_waiter, &warm_ctx, 36 * 1024);
    while (atomic_load(&warm_ready) < warm_n) tsuzuri_tz_yield();
    CHECK(tsuzuri_tz_chan_close(warm_ch) == TZR_OK);
    join(scope);
    CHECK(atomic_load(&warm_done) == warm_n);
    free(warm_ch);
#if !defined(_WIN32)
    if (!TZR_IS_SANITIZED && tzr_sched.page_size <= 16 * 1024) {
        /* 32 Class 0 stacks per 2 MiB slab: warm_n routines need at most ceil(warm_n / 32) + 1 slabs. */
        uint64_t max_slabs = (uint64_t)((warm_n + 31) / 32 + 1);
        CHECK(atomic_load(&tzr_sched.stack_maps[TZR_CLASS_SMALL]) <= max_slabs);
    }
#endif
    uint64_t maps_steady = atomic_load(&tzr_sched.stack_maps[TZR_CLASS_SMALL]);
    uint64_t unmaps_steady = atomic_load(&tzr_sched.stack_unmaps[TZR_CLASS_SMALL]);
    atomic_store(&counter, 0);
    double churn_t0 = seconds();
    for (int wave = 0; wave < 200; wave++) {
        scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 500; i++) tsuzuri_tz_spawn_sized(incr, (void *)(intptr_t)1, 36 * 1024);
        join(scope);
    }
    double churn_sec = seconds() - churn_t0;
    CHECK(atomic_load(&counter) == 100000);
    CHECK(atomic_load(&tzr_sched.stack_maps[TZR_CLASS_SMALL]) == maps_steady);
    CHECK(atomic_load(&tzr_sched.stack_unmaps[TZR_CLASS_SMALL]) == unmaps_steady);

    /* C10K: 10,000 concurrent Class 0 routines parked on a Channel (reduced under TSan for speed). */
#if defined(TZR_TSAN)
    const int idle_n = 1000;
#else
    const int idle_n = 10000;
#endif
    tzr_chan *hold = chan_make(8, 0);
    _Atomic int64_t ready = 0, done = 0;
    tiered_idle_ctx ctx = {hold, &ready, &done};
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < idle_n; i++) tsuzuri_tz_spawn_sized(tiered_idle_waiter, &ctx, 36 * 1024);
    while (atomic_load(&ready) < idle_n) tsuzuri_tz_yield();
    CHECK(tsuzuri_tz_chan_close(hold) == TZR_OK);
    join(scope);
    CHECK(atomic_load(&done) == idle_n);
    free(hold);

    printf("tiered stacks: 100000 churn in %.3f s (0 maps/unmaps), %d idle routines: ok\n", churn_sec, idle_n);
}

static void test_failures(void) {
    int s = run_child("child-deadlock");
    CHECK_EXITED(s, 42);
    s = run_child("child-deadlock-scope");
    CHECK_EXITED(s, 43);
    s = run_child("child-overflow");
    CHECK_OVERFLOWED(s);
    printf("deadlock and overflow: ok\n");
}

/* 13. callee-saved floating-point registers survive switches */
static double fp_work(int yield) {
    double a = 1.1, b = 2.2, c = 3.3, d = 4.4, e = 5.5, f = 6.6, g = 7.7, h = 8.8;
    for (int i = 0; i < 2000; i++) {
        a = a * 1.0000001 + b; b = b * 0.9999999 + c; c = c + d * 1e-9; d = d - e * 1e-9;
        e = e * 1.0000002; f = f + g * 1e-7; g = g * 0.9999998; h = h + a * 1e-12;
        if (yield) tsuzuri_tz_yield();
    }
    return a + b + c + d + e + f + g + h;
}
static double fp_expected;
static void fp_routine(void *env) {
    (void)env;
    CHECK(fp_work(1) == fp_expected);
}
static void test_fp(void) {
    fp_expected = fp_work(0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 64; i++) tsuzuri_tz_go(fp_routine, NULL);
    join(scope);
    printf("fp registers: ok\n");
}

/* 16. the end of a boundary (TZ02): an empty scope returns at once, a full one after its tzroutines */
/* 23. the messages of the generated code's traps (TZ02, TZ03): a child writes them all */
static void report_body(void) {
    for (int32_t what = 0; what <= 9; what++) tsuzuri_tz_report(what); /* 0 and 9 write nothing */
    _exit(47);
}
static void test_report(void) {
    CHECK_EXITED(run_child("child-report"), 47);
    printf("report: ok\n");
}

static void test_boundary(void) {
    tsuzuri_tz_boundary_leave(tsuzuri_tz_scope_enter());
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 100; i++) tsuzuri_tz_go(incr, (void *)(intptr_t)1);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&counter) == 100);
    CHECK(tsuzuri_tz_count() == 1);
    printf("boundary: ok\n");
}

/* 15. a sleep whose deadline saturates at INT64_MAX, next to short ones: the timer thread then
 * waits for at most a day at a time instead of computing a deadline that overflows (UBSan checks) */
static void forever_sleeper(void *env) {
    (void)env;
    tsuzuri_tz_sleep(INT64_MAX);
}
static void test_long_sleep(void) {
    tsuzuri_tz_go(forever_sleeper, NULL); /* in the root scope: nothing waits for it */
    CHECK(tsuzuri_tz_sleep(20000000) == 0);
    CHECK(tsuzuri_tz_sleep(1000000) == 0);
    CHECK(tsuzuri_tz_count() == 2);
    printf("long sleep: ok\n");
}

/* 17. each tzroutine keeps its own rounding mode across switches (MXCSR on x86-64, FPCR on
 * aarch64), and a new one starts with round-to-nearest */
static void fp_mode_routine(void *env) {
    int mode = (int)(intptr_t)env;
    CHECK(fegetround() == FE_TONEAREST);
    CHECK(fesetround(mode) == 0);
    for (int i = 0; i < 200; i++) {
        tsuzuri_tz_yield();
        CHECK(fegetround() == mode);
    }
    fesetround(FE_TONEAREST);
}
static void fp_leave_upward(void *env) {
    (void)env;
    CHECK(fesetround(FE_UPWARD) == 0); /* returns without restoring it */
}
static void fp_check_default(void *env) {
    (void)env;
    CHECK(fegetround() == FE_TONEAREST);
}
/* the exception flags are per routine too: x87's status word and MXCSR's flags on x86-64, FPSR on
 * aarch64 (fetestexcept reads them all) */
static void fp_flag_raiser(void *env) {
    (void)env;
    feclearexcept(FE_ALL_EXCEPT);
    feraiseexcept(FE_INVALID);
    for (int i = 0; i < 100; i++) {
        tsuzuri_tz_yield();
        CHECK(fetestexcept(FE_INVALID) != 0);
    }
    feclearexcept(FE_ALL_EXCEPT);
}
static void fp_flag_clean(void *env) {
    (void)env;
    CHECK(fetestexcept(FE_ALL_EXCEPT) == 0);
    for (int i = 0; i < 100; i++) {
        tsuzuri_tz_yield();
        CHECK(fetestexcept(FE_ALL_EXCEPT) == 0);
    }
}
#if defined(__x86_64__)
/* x87 alone: 0/0 sets the invalid flag (masked) of the x87 status word */
static unsigned x87_status(void) {
    unsigned short status;
    __asm__ volatile("fnstsw %0" : "=m"(status));
    return status & 0x3f;
}
static void x87_raiser(void *env) {
    (void)env;
    __asm__ volatile("fnclex\n fldz\n fldz\n fdivrp\n fstp %%st(0)" ::: "memory");
    for (int i = 0; i < 100; i++) {
        tsuzuri_tz_yield();
        CHECK(x87_status() & 1);
    }
    __asm__ volatile("fnclex");
}
static void x87_clean(void *env) {
    (void)env;
    CHECK(x87_status() == 0);
    for (int i = 0; i < 100; i++) {
        tsuzuri_tz_yield();
        CHECK(x87_status() == 0);
    }
}
#endif
static void test_fp_mode(void) {
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 64; i++) tsuzuri_tz_go(fp_mode_routine, (void *)(intptr_t)(i % 2 ? FE_UPWARD : FE_TONEAREST));
    join(scope);
    /* a reused G (or Windows fiber) does not keep the mode its last routine left */
    for (int round = 0; round < 4; round++) {
        scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 64; i++) tsuzuri_tz_go(fp_leave_upward, NULL);
        join(scope);
        scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 64; i++) tsuzuri_tz_go(fp_check_default, NULL);
        join(scope);
    }
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 64; i++) tsuzuri_tz_go(i % 2 ? fp_flag_raiser : fp_flag_clean, NULL);
    join(scope);
#if defined(__x86_64__)
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 64; i++) tsuzuri_tz_go(i % 2 ? x87_raiser : x87_clean, NULL);
    join(scope);
#endif
    printf("fp rounding modes: ok\n");
}

/* 18. a finite wake of more than 64 waiters wakes that many; the rest stay */
static _Atomic uint64_t wake_word;
static void wake_waiter(void *env) {
    (void)env;
    CHECK(tsuzuri_tz_addr_wait(&wake_word, 0) == 0);
    atomic_fetch_add(&counter, 1);
}
static int64_t queued_waiters(void *addr) {
    size_t b = tzr_bucket(addr);
    int64_t n = 0;
    tzr_lock_acquire(&tzr_buckets[b].lock);
    for (tzr_waiter *w = tzr_buckets[b].first; w; w = w->next) n += w->addr == addr;
    tzr_lock_release(&tzr_buckets[b].lock);
    return n;
}
static void test_wake_many(void) {
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 200; i++) tsuzuri_tz_go(wake_waiter, NULL);
    while (queued_waiters((void *)&wake_word) < 200) tsuzuri_tz_yield();
    atomic_store(&wake_word, 1);
    CHECK(tsuzuri_tz_addr_wake(&wake_word, 150) == 150);
    CHECK(queued_waiters((void *)&wake_word) == 50);
    CHECK(tsuzuri_tz_addr_wake(&wake_word, -1) == 50);
    join(scope);
    CHECK(atomic_load(&counter) == 200);
    /* a WaitGroup counter that would pass INT64_MAX is an error, not an overflow (UBSan checks) */
    _Atomic uint64_t group = 0;
    CHECK(tsuzuri_tz_waitgroup_add(&group, INT64_MAX) == 0);
    CHECK(tsuzuri_tz_waitgroup_add(&group, 1) == 1);
    printf("wake many: ok\n");
}

/* 19. Routine.count is exact as soon as a join returns */
static void test_count_after_join(void) {
    for (int round = 0; round < 2000; round++) {
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 4; i++) tsuzuri_tz_go(incr, (void *)(intptr_t)1);
        join(scope);
        CHECK(tsuzuri_tz_count() == 1);
    }
    printf("count after join: ok\n");
}

/* 20. the deadlock detector sees the end of the last running thread and the last timer, and a
 * select over many cases fits in a small stack (children with a watchdog) */
static void watchdog_sleep(void) {
#if defined(_WIN32)
    Sleep(20000);
#else
    sleep(20);
#endif
}
#if defined(_WIN32)
static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    watchdog_sleep();
    _exit(97);
}
static void start_watchdog(void) { CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL)); }
#else
static void *watchdog(void *arg) {
    (void)arg;
    watchdog_sleep();
    _exit(97);
}
static void start_watchdog(void) {
    pthread_t thread;
    pthread_create(&thread, NULL, watchdog, NULL);
    pthread_detach(thread);
}
#endif
static void *leaving_thread(void *arg) {
    tsuzuri_tz_count(); /* becomes a pseudo-G, running */
    (void)tzr_current();
    atomic_store((_Atomic int *)arg, 1);
    for (int i = 0; i < 100; i++) tsuzuri_tz_yield();
    return NULL; /* its exit leaves only parked participants */
}
#if defined(_WIN32)
static DWORD WINAPI leaving_entry(LPVOID arg) {
    leaving_thread(arg);
    return 0;
}
#endif
static void exit_deadlock_body(void) {
    start_watchdog();
    tzr_chan *c = chan_make(8, 0);
    _Atomic int started = 0;
#if defined(_WIN32)
    HANDLE thread = CreateThread(NULL, 0, leaving_entry, (void *)&started, 0, NULL);
    CloseHandle(thread);
#else
    pthread_t thread;
    pthread_create(&thread, NULL, leaving_thread, (void *)&started);
    pthread_detach(thread);
#endif
    while (!atomic_load(&started)) tsuzuri_tz_yield();
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(blocked, c);
    _exit(tsuzuri_tz_scope_leave(scope) == 1 ? 44 : 1);
    (void)thread;
}
static void sleep_then_block(void *env) {
    CHECK(tsuzuri_tz_sleep(5000000) == 0);
    blocked(env);
}
static void timer_deadlock_body(void) {
    start_watchdog();
    tzr_chan *c = chan_make(8, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 8; i++) tsuzuri_tz_go(sleep_then_block, c);
    _exit(tsuzuri_tz_scope_leave(scope) == 1 ? 45 : 1);
}
static void big_select_routine(void *env) {
    (void)env;
    int64_t n = 40000;
    tzr_chan **channels = calloc((size_t)n, sizeof *channels);
    tzr_scase *cases = calloc((size_t)n, sizeof *cases);
    int64_t values[1];
    for (int64_t i = 0; i < n; i++) {
        channels[i] = chan_make(8, 1);
        cases[i] = (tzr_scase){.c = channels[i], .elem = values};
    }
    int64_t one = 7;
    CHECK(tsuzuri_tz_chan_send(channels[n / 2], &one, 0) == TZR_OK);
    int32_t ok;
    CHECK(tsuzuri_tz_select(cases, n, 1, &ok) == n / 2 && ok == 1 && values[0] == 7);
    CHECK(tsuzuri_tz_select(cases, n, 0, &ok) == -1);
    for (int64_t i = 0; i < n; i++) free(channels[i]);
    free(channels);
    free(cases);
}
static void big_select_body(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(big_select_routine, NULL);
    join(scope);
}
/* A host thread that handles a deadlock status (as --trap-mode return lets it) can wait again: the
 * verdict is retired, its wait records are gone, and a later deadlock is found again. */
static void recover_body(void) {
    start_watchdog();
    tzr_chan *c = chan_make(8, 0);
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_DEADLOCK);
    CHECK(c->recvq.first == NULL); /* the record of the wait is not left in the queue */
    CHECK(tsuzuri_tz_chan_send(c, &v, 1) == TZR_DEADLOCK);
    CHECK(c->sendq.first == NULL);
    static _Atomic uint64_t word = 1;
    CHECK(tsuzuri_tz_addr_wait(&word, 1) == 2);
    CHECK(queued_waiters((void *)&word) == 0);
    CHECK(tsuzuri_tz_addr_wake(&word, -1) == 0);
    /* and an ordinary wait still works */
    tzr_chan *buffered = chan_make(8, 1);
    v = 7;
    CHECK(tsuzuri_tz_chan_send(buffered, &v, 1) == TZR_OK);
    CHECK(tsuzuri_tz_chan_recv(buffered, &v, 1) == TZR_OK && v == 7);
    CHECK(tsuzuri_tz_sleep(1000000) == 0);
    _exit(46);
}
static void test_detector(void) {
    int s = run_child("child-exit-deadlock");
    CHECK_EXITED(s, 44);
    for (int i = 0; i < 4; i++) {
        s = run_child("child-timer-deadlock");
        CHECK_EXITED(s, 45);
    }
    s = run_child("child-recover");
    CHECK_EXITED(s, 46);
    s = run_child_with("child-big-select", "64"); /* 64 KiB stacks */
    CHECK_EXITED(s, 0);
    printf("detector and large select: ok\n");
}

/* 21. a routine queued behind two routines that hand off to each other through runnext still runs
 * (with one P, the hand-off would otherwise keep the local ring waiting forever) */
static _Atomic int starve_stop;
typedef struct { tzr_chan *ping, *pong; } starve_pair;
static void starve_flag(void *env) {
    (void)env;
    atomic_store(&starve_stop, 1);
}
static void starve_ponger(void *env) {
    starve_pair *pair = env;
    int64_t v;
    while (tsuzuri_tz_chan_recv(pair->ping, &v, 1) == TZR_OK && v >= 0) CHECK(tsuzuri_tz_chan_send(pair->pong, &v, 1) == TZR_OK);
}
static void starve_pinger(void *env) {
    starve_pair *pair = env;
    for (int64_t round = 0; !atomic_load(&starve_stop); round++) {
        int64_t v = round, w;
        CHECK(tsuzuri_tz_chan_send(pair->ping, &v, 1) == TZR_OK);
        /* spawned into runnext, then pushed to the ring when the receive below wakes the partner */
        if (round == 10) tsuzuri_tz_go(starve_flag, NULL);
        CHECK(tsuzuri_tz_chan_recv(pair->pong, &w, 1) == TZR_OK && w == round);
    }
    int64_t stop = -1;
    CHECK(tsuzuri_tz_chan_send(pair->ping, &stop, 1) == TZR_OK);
}
static void starve_root(void *env) {
    tsuzuri_tz_go(starve_ponger, env);
    tsuzuri_tz_go(starve_pinger, env);
}
static void test_starvation(void) {
    start_watchdog();
    starve_pair pair = {chan_make(8, 0), chan_make(8, 0)};
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(starve_root, &pair);
    join(scope);
    free(pair.ping);
    free(pair.pong);
    printf("no starvation behind runnext: ok\n");
}

/* 22. two receive cases on the same channel are both chosen when the select has to wait */
typedef struct { tzr_chan *c; int64_t rounds; } same_feed;
static void same_feeder(void *env) {
    same_feed *feed = env;
    for (int64_t i = 0; i < feed->rounds; i++) {
        for (;;) { /* send once the select is waiting on both cases */
            tzr_lock_acquire(&feed->c->lock);
            int waiting = feed->c->recvq.first != NULL && feed->c->recvq.first != feed->c->recvq.last;
            tzr_lock_release(&feed->c->lock);
            if (waiting) break;
            tsuzuri_tz_yield();
        }
        CHECK(tsuzuri_tz_chan_send(feed->c, &i, 1) == TZR_OK);
    }
}
static void test_select_same(void) {
    same_feed feed = {chan_make(8, 0), 4000};
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(same_feeder, &feed);
    int64_t hits[2] = {0, 0};
    for (int64_t i = 0; i < feed.rounds; i++) {
        int64_t a = -1, b = -1;
        tzr_scase cases[2] = {{.c = feed.c, .elem = &a}, {.c = feed.c, .elem = &b}};
        int32_t ok;
        int64_t k = tsuzuri_tz_select(cases, 2, 1, &ok);
        CHECK((k == 0 || k == 1) && ok == 1 && (k == 0 ? a : b) == i);
        hits[k]++;
    }
    join(scope);
    CHECK(hits[0] > 1000 && hits[1] > 1000);
    printf("select on one channel twice: %lld / %lld\n", (long long)hits[0], (long long)hits[1]);
    free(feed.c);
}

/* TZ08: blocking calls nest, and after the outer exit the G has a P again: it spawns and switches,
 * and with one P the tzroutines that it spawned run. */
static _Atomic int64_t blocking_hits;
static void blocking_child(void *env) {
    (void)env;
    atomic_fetch_add(&blocking_hits, 1);
}
static void blocking_routine(void *env) {
    (void)env;
    tsuzuri_tz_blocking_enter();
    tsuzuri_tz_blocking_enter();
    for (volatile int spin = 0; spin < 20000; spin++) {
    }
    tsuzuri_tz_blocking_exit();
    tsuzuri_tz_blocking_exit();
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 4; i++) tsuzuri_tz_go(blocking_child, NULL);
    tsuzuri_tz_yield();
    join(scope);
    atomic_fetch_add(&blocking_hits, 100);
}
static void test_blocking(void) {
    for (int round = 0; round < 50; round++) {
        atomic_store(&blocking_hits, 0);
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 8; i++) tsuzuri_tz_go(blocking_routine, NULL);
        join(scope);
        CHECK(atomic_load(&blocking_hits) == 8 * 104);
    }
}

/* TZ02, TZ08: the spawn of the main thread makes sysmon give the P of a blocking call to an M, and
 * the G leaves its call before that M runs, so it waits for the P. The M hands the P over and parks:
 * it stops spinning, or tzr_wakep would never start an M again and the next spawn of the main thread
 * would wait for nobody. With one P, the first round sets this up. */
static _Atomic int donor_inside;
static _Atomic int donor_leave;
static _Atomic int64_t donor_hits;
static void donor_child(void *env) {
    (void)env;
    atomic_fetch_add(&donor_hits, 1);
}
static void donor_blocker(void *env) {
    (void)env;
    tsuzuri_tz_blocking_enter();
    atomic_store(&donor_inside, 1);
    while (!atomic_load(&donor_leave)) {
    }
    tsuzuri_tz_blocking_exit();
    atomic_fetch_add(&donor_hits, 100);
}
static void test_donor(void) {
    for (int round = 0; round < 100; round++) {
        atomic_store(&donor_inside, 0);
        atomic_store(&donor_leave, 0);
        atomic_store(&donor_hits, 0);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(donor_blocker, NULL);
        while (!atomic_load(&donor_inside)) tzr_os_yield();
        tsuzuri_tz_go(donor_child, NULL);
        atomic_store(&donor_leave, 1);
        join(scope);
        CHECK(atomic_load(&donor_hits) == 101);
        /* The Ms that looked for work park within microseconds; a loaded runner may not run a woken
         * M for a while (the windows.yml run of #88 waited longer than 2 s once), and the bound is only
         * for a spinner that never parks. The value that ends the wait is the one that counts (TZ16):
         * an M that ran the round's last G begins to look for work, and spins for microseconds, after
         * the scope's join returned, so a second read after a read of 0 may see it. */
        double t = seconds();
        int spinning;
        while ((spinning = atomic_load(&tzr_sched.nmspinning)) != 0 && seconds() - t < 10.0) tzr_os_yield();
        if (spinning != 0) {
            fprintf(stderr, "%s:%d: check failed: nmspinning == 0 within 10 s of round %d: it is %d\n", __FILE__, __LINE__, round, spinning);
            dump_scheduler("at the failure");
            /* whether the count comes back at all tells a late M from a lost one */
            while (atomic_load(&tzr_sched.nmspinning) != 0 && seconds() - t < 30.0) tzr_os_yield();
            fprintf(stderr, "nmspinning is %d %.3f s after the round\n", atomic_load(&tzr_sched.nmspinning), seconds() - t);
            dump_scheduler("after the longer wait");
            exit(1);
        }
    }
}

/* 25. timers (TZ05). The channel blocks come from the caller, as the generated code allocates them;
 * `timer_blocks` counts them as the program's allocator would. */
static _Atomic int64_t timer_blocks;
static tzr_chan *timer_block(void) {
    atomic_fetch_add(&timer_blocks, 1);
    tzr_chan *block = calloc(1, sizeof(tzr_chan) + sizeof(int64_t));
    CHECK(block != NULL);
    return block;
}
static void timer_block_free(void *block) {
    atomic_fetch_sub(&timer_blocks, 1);
    free(block);
}
/* The drop of one channel handle, as the generated code's. */
static void timer_chan_drop(tzr_chan *c) {
    if (tsuzuri_tz_chan_release(c)) timer_block_free(c);
}
/* The timers in the heap. Not tzr_sched.ntimers: the timer thread lowers it after it has started a
 * fired after_func's tzroutine (so that the detector never sees neither), which may have run and
 * ended by then. */
static int64_t pending_timers(void) {
    tzr_lock_acquire(&tzr_timers.lock);
    int64_t count = (int64_t)tzr_timers.count;
    tzr_lock_release(&tzr_timers.lock);
    return count;
}
static void *timer_after(int64_t ns, tzr_chan *block) {
    return tsuzuri_tz_timer_new(block, timer_block_free, ns, 0, TZR_TIMER_SEND, 0, NULL, NULL, NULL);
}
static void *timer_handle(int kind, int64_t ns) {
    return tsuzuri_tz_timer_new(timer_block(), timer_block_free, ns, kind == TZR_TIMER_TICK ? ns : 0, kind, 1, NULL,
                                NULL, NULL);
}

/* Time.after: one time, not before the deadline; the timer lets go of its reference by the end of
 * the boundary, so the caller's drop frees the block */
static int64_t timer_received;
static void timer_receiver(void *env) {
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(env, &v, 1) == TZR_OK);
    timer_received = v;
}
static void test_timer_channel(void) {
    void *scope = tsuzuri_tz_scope_enter();
    int64_t start = tzr_nanotime();
    tzr_chan *c = timer_block();
    timer_after(20000000, c);
    tsuzuri_tz_go(timer_receiver, c);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(timer_received >= start + 20000000);
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(c, &v, 0) == TZR_WOULD_BLOCK);
    CHECK(atomic_load(&c->refs) == 1);
    timer_chan_drop(c);
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    /* the main thread waits on one too */
    scope = tsuzuri_tz_scope_enter();
    c = timer_block();
    start = tzr_nanotime();
    timer_after(5000000, c);
    CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK && v >= start + 5000000);
    timer_chan_drop(c);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    printf("timer channel: ok\n");
}

/* Timer.stop and Timer.reset: a stopped timer sends nothing, and no time sent before a stop or a
 * reset is received after it */
static void test_timer_stop(void) {
    void *scope = tsuzuri_tz_scope_enter();
    void *t = timer_handle(TZR_TIMER_SEND, INT64_MAX);
    tzr_chan *c = tsuzuri_tz_timer_chan(t);
    CHECK(pending_timers() == 1);
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    CHECK(tsuzuri_tz_timer_stop(t) == 0);
    CHECK(pending_timers() == 0);
    int64_t start = tzr_nanotime(), v = 0;
    CHECK(tsuzuri_tz_timer_reset(t, 5000000) == 0);
    CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK && v >= start + 5000000);
    CHECK(tsuzuri_tz_timer_stop(t) == 0); /* it fired */
    CHECK(tsuzuri_tz_timer_reset(t, INT64_MAX) == 0);
    CHECK(tsuzuri_tz_timer_reset(t, 1) == 1);
    CHECK(tsuzuri_tz_sleep(20000000) == 0);
    CHECK(tsuzuri_tz_chan_length(c) == 1); /* sent into the buffer */
    CHECK(tsuzuri_tz_timer_reset(t, INT64_MAX) == 0);
    CHECK(tsuzuri_tz_chan_length(c) == 0); /* the reset dropped it */
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    /* a stopped timer never sends: nothing after its deadline */
    CHECK(tsuzuri_tz_timer_reset(t, 1000000) == 0);
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    CHECK(tsuzuri_tz_sleep(10000000) == 0);
    CHECK(tsuzuri_tz_chan_recv(c, &v, 0) == TZR_WOULD_BLOCK);
    tsuzuri_tz_timer_free(t);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&timer_blocks) == 1); /* the channel handle keeps the block */
    timer_chan_drop(c);
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    printf("timer stop: ok\n");
}

/* A program may send on a timer's channel too: a stop or a reset that empties the full buffer lets a
 * sender that waits for room put its item in, as a receive would, and the next receive takes it. */
static void timer_chan_sender(void *env) {
    int64_t v = 42;
    CHECK(tsuzuri_tz_chan_send(env, &v, 1) == TZR_OK);
}
static int sender_queued(tzr_chan *c) {
    tzr_lock_acquire(&c->lock);
    int queued = c->sendq.first != NULL;
    tzr_lock_release(&c->lock);
    return queued;
}
static void test_timer_senders(void) {
    for (int reset = 0; reset < 2; reset++) {
        void *scope = tsuzuri_tz_scope_enter();
        void *t = timer_handle(TZR_TIMER_SEND, INT64_MAX);
        tzr_chan *c = tsuzuri_tz_timer_chan(t);
        int64_t v = 7;
        CHECK(tsuzuri_tz_chan_send(c, &v, 0) == TZR_OK); /* the buffer of one is full */
        tsuzuri_tz_go(timer_chan_sender, c);
        while (!sender_queued(c)) CHECK(tsuzuri_tz_sleep(100000) == 0);
        if (reset) CHECK(tsuzuri_tz_timer_reset(t, INT64_MAX) == 1);
        else CHECK(tsuzuri_tz_timer_stop(t) == 1);
        CHECK(!sender_queued(c) && tsuzuri_tz_chan_length(c) == 1);
        CHECK(tsuzuri_tz_chan_recv(c, &v, 0) == TZR_OK && v == 42);
        CHECK(tsuzuri_tz_chan_recv(c, &v, 0) == TZR_WOULD_BLOCK);
        tsuzuri_tz_timer_free(t);
        tsuzuri_tz_boundary_leave(scope);
        timer_chan_drop(c);
    }
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    printf("timer senders: ok\n");
}

/* Ticker: five times in order; a tick that the receiver has not taken the last one of is dropped;
 * stop ends it and drops what it sent; reset starts it again */
static void test_ticker(void) {
    void *scope = tsuzuri_tz_scope_enter();
    void *t = timer_handle(TZR_TIMER_TICK, 2000000);
    tzr_chan *c = tsuzuri_tz_timer_chan(t);
    int64_t last = 0, v = 0;
    for (int i = 0; i < 5; i++) {
        CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK);
        CHECK(v > last);
        last = v;
    }
    CHECK(tsuzuri_tz_sleep(30000000) == 0);
    CHECK(tsuzuri_tz_chan_length(c) == 1);
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    CHECK(tsuzuri_tz_chan_length(c) == 0);
    CHECK(tsuzuri_tz_sleep(10000000) == 0);
    CHECK(tsuzuri_tz_chan_recv(c, &v, 0) == TZR_WOULD_BLOCK);
    CHECK(tsuzuri_tz_timer_reset(t, 1000000) == 0);
    for (int i = 0; i < 3; i++) CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK && v > last);
    CHECK(pending_timers() == 1);
    tsuzuri_tz_timer_free(t);
    CHECK(pending_timers() == 0);
    timer_chan_drop(c);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&timer_blocks) == 0);
    printf("ticker: ok\n");
}

/* Time.tick: once the caller's handle is gone, the next tick stops it and frees the block */
static void test_ticker_drop(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tzr_chan *c = timer_block();
    tsuzuri_tz_timer_new(c, timer_block_free, 1000000, 1000000, TZR_TIMER_TICK, 0, NULL, NULL, NULL);
    int64_t v = 0;
    for (int i = 0; i < 3; i++) CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK);
    timer_chan_drop(c);
    while (atomic_load(&timer_blocks) != 0) CHECK(tsuzuri_tz_sleep(1000000) == 0);
    CHECK(pending_timers() == 0);
    tsuzuri_tz_boundary_leave(scope);
    printf("ticker drop: ok\n");
}

/* Time.after_func: the function runs once on a new tzroutine of the boundary; a stopped one keeps
 * it for a reset, and the drop of the handle drops it without a call */
static _Atomic int64_t func_runs, func_drops;
static void func_run(void *box) {
    CHECK(box == &func_runs);
    CHECK(tzr_current()->kind == TZR_KIND_ROUTINE);
    atomic_fetch_add(&func_runs, 1);
}
static void func_drop(void *box) {
    CHECK(box == &func_runs);
    atomic_fetch_add(&func_drops, 1);
}
static void *timer_after(int64_t ns, tzr_chan *block);
static void func_waits_for_timer(void *box) {
    CHECK(box == &func_runs);
    tzr_chan *c = timer_block();
    timer_after(2000000, c);
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK);
    timer_chan_drop(c);
    atomic_fetch_add(&func_runs, 1);
}
static void *timer_func(int64_t ns) {
    return tsuzuri_tz_timer_new(timer_block(), timer_block_free, ns, 0, TZR_TIMER_FUNC, 1, func_run, func_drop,
                                &func_runs);
}
static void test_after_func(void) {
    atomic_store(&func_runs, 0);
    atomic_store(&func_drops, 0);
    void *scope = tsuzuri_tz_scope_enter();
    void *t = timer_func(5000000);
    tzr_chan *c = tsuzuri_tz_timer_chan(t);
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_CLOSED); /* closed and empty */
    while (atomic_load(&func_runs) == 0) CHECK(tsuzuri_tz_sleep(1000000) == 0);
    CHECK(tsuzuri_tz_timer_reset(t, 1) == 0); /* it ran: there is nothing to start again */
    CHECK(tsuzuri_tz_timer_stop(t) == 0 && pending_timers() == 0);
    tsuzuri_tz_timer_free(t);
    timer_chan_drop(c);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&func_runs) == 1 && atomic_load(&func_drops) == 0);
    scope = tsuzuri_tz_scope_enter();
    t = timer_func(INT64_MAX);
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    CHECK(tsuzuri_tz_timer_reset(t, INT64_MAX) == 0); /* the same function, again */
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    CHECK(tsuzuri_tz_timer_reset(t, 1000000) == 0);
    while (atomic_load(&func_runs) == 1) CHECK(tsuzuri_tz_sleep(1000000) == 0);
    tsuzuri_tz_timer_free(t);
    t = timer_func(INT64_MAX);
    CHECK(tsuzuri_tz_timer_stop(t) == 1);
    tsuzuri_tz_timer_free(t);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&func_runs) == 2 && atomic_load(&func_drops) == 1);
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    printf("after func: ok\n");
}

/* The end of a boundary stops its pending timers without waiting for them: Time.after's and
 * Time.tick's go with their references, a handle's record stays stopped for its drop, and an
 * after_func's function is dropped. One that fires as the boundary ends runs and is waited for,
 * or is dropped: never both, never neither. */
static void test_boundary_timers(void) {
    atomic_store(&func_runs, 0);
    atomic_store(&func_drops, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tzr_chan *after = timer_block();
    timer_after(INT64_MAX, after);
    tzr_chan *tick = timer_block();
    tsuzuri_tz_timer_new(tick, timer_block_free, INT64_MAX, INT64_MAX, TZR_TIMER_TICK, 0, NULL, NULL, NULL);
    void *timer = timer_handle(TZR_TIMER_SEND, INT64_MAX);
    void *func = timer_func(INT64_MAX);
    timer_chan_drop(after);
    timer_chan_drop(tick);
    CHECK(pending_timers() == 4);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(pending_timers() == 0);
    CHECK(atomic_load(&timer_blocks) == 2); /* the handles' records keep their channels */
    CHECK(atomic_load(&func_runs) == 0 && atomic_load(&func_drops) == 1);
    CHECK(tsuzuri_tz_timer_stop(timer) == 0 && tsuzuri_tz_timer_stop(func) == 0);
    tsuzuri_tz_timer_free(timer);
    tsuzuri_tz_timer_free(func);
    CHECK(atomic_load(&timer_blocks) == 0 && atomic_load(&func_drops) == 1);
    enum { N = 1000 };
    static void *funcs[N];
    for (int round = 0; round < 3; round++) {
        atomic_store(&func_runs, 0);
        atomic_store(&func_drops, 0);
        scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < N; i++) funcs[i] = timer_func(i % 3 == 0 ? 0 : (int64_t)(i % 50) * 20000);
        tsuzuri_tz_boundary_leave(scope);
        CHECK(atomic_load(&func_runs) + atomic_load(&func_drops) == N);
        CHECK(pending_timers() == 0);
        for (int i = 0; i < N; i++) tsuzuri_tz_timer_free(funcs[i]);
        CHECK(atomic_load(&func_runs) + atomic_load(&func_drops) == N);
    }
    CHECK(atomic_load(&timer_blocks) == 0);
    /* a stopped after_func whose Timer outlives the boundary: the boundary drops its function, and
     * a later reset has nothing to start */
    atomic_store(&func_runs, 0);
    atomic_store(&func_drops, 0);
    scope = tsuzuri_tz_scope_enter();
    void *kept = timer_func(INT64_MAX);
    CHECK(tsuzuri_tz_timer_stop(kept) == 1);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&func_drops) == 1 && atomic_load(&func_runs) == 0);
    CHECK(tsuzuri_tz_timer_reset(kept, 1) == 0);
    CHECK(tsuzuri_tz_sleep(5000000) == 0);
    CHECK(atomic_load(&func_runs) == 0 && pending_timers() == 0);
    tsuzuri_tz_timer_free(kept);
    CHECK(atomic_load(&func_drops) == 1 && atomic_load(&timer_blocks) == 0);
    /* an after_func that fires as the boundary ends and waits for a timer of its own: the boundary
     * waits for it instead of stopping the timer it waits for */
    for (int round = 0; round < 200; round++) {
        atomic_store(&func_runs, 0);
        atomic_store(&func_drops, 0);
        scope = tsuzuri_tz_scope_enter();
        void *later = tsuzuri_tz_timer_new(timer_block(), timer_block_free, round % 2, 0, TZR_TIMER_FUNC, 1,
                                           func_waits_for_timer, func_drop, &func_runs);
        tsuzuri_tz_boundary_leave(scope);
        CHECK(atomic_load(&func_runs) + atomic_load(&func_drops) == 1);
        tsuzuri_tz_timer_free(later);
    }
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    printf("boundary timers: ok\n");
}

#if !defined(_WIN32)
/* Time.msleep on a tzroutine waits through the hook that the scheduler installs: 2,000 of them
 * sleep at once without holding the Ms. A thread is not a tzroutine: os.c stops it itself. */
static void hook_sleeper(void *env) {
    (void)env;
    int32_t (*hook)(int64_t) = atomic_load(&tsuzuri_os_sleep_hook);
    CHECK(hook != NULL && hook(20000000) == 1);
    atomic_fetch_add(&counter, 1);
}
static void test_sleep_ms_hook(void) {
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    double t = seconds();
    for (int i = 0; i < 2000; i++) tsuzuri_tz_go(hook_sleeper, NULL);
    join(scope);
    double e = seconds() - t;
    CHECK(atomic_load(&counter) == 2000);
    CHECK(e >= 0.020);
    CHECK(atomic_load(&tsuzuri_os_sleep_hook)(1) == 0);
    printf("sleep_ms hook: 2000 x 20 ms in %.3f s\n", e);
}
#else
static void test_sleep_ms_hook(void) { printf("sleep_ms hook: no os.c on Windows\n"); }
#endif

/* W41: 1 ms sleeps on both the main thread (pseudo-G) and a tzroutine never wake before their
 * deadline, and a 1 ms sleep added while a 10 s SEND timer is at the top of the heap wakes the
 * timer thread early before the 10 s timer fires. */
typedef struct {
    double sum_ms;
    double min_ms;
} timer_hires_stats;
static void timer_hires_sleeper(void *env) {
    timer_hires_stats *stats = env;
    for (int i = 0; i < 50; i++) {
        int64_t start = tzr_nanotime();
        CHECK(tsuzuri_tz_sleep(1000000) == 0);
        int64_t elapsed = tzr_nanotime() - start;
        CHECK(elapsed >= 1000000);
        double ms = (double)elapsed / 1000000.0;
        stats->sum_ms += ms;
        if (ms < stats->min_ms) stats->min_ms = ms;
    }
}
typedef struct {
    tzr_chan *done;
    int64_t woke_at;
} timer_hires_early;
static void timer_hires_early_sleeper(void *env) {
    timer_hires_early *early = env;
    int64_t start = tzr_nanotime();
    CHECK(tsuzuri_tz_sleep(1000000) == 0);
    int64_t now = tzr_nanotime();
    CHECK(now >= start + 1000000);
    early->woke_at = now;
    int64_t token = 1;
    CHECK(tsuzuri_tz_chan_send(early->done, &token, 1) == TZR_OK);
}
static void test_timer_hires(void) {
    timer_hires_stats stats = { 0.0, 1e9 };
    for (int i = 0; i < 50; i++) {
        int64_t start = tzr_nanotime();
        CHECK(tsuzuri_tz_sleep(1000000) == 0);
        int64_t elapsed = tzr_nanotime() - start;
        CHECK(elapsed >= 1000000);
        double ms = (double)elapsed / 1000000.0;
        stats.sum_ms += ms;
        if (ms < stats.min_ms) stats.min_ms = ms;
    }
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(timer_hires_sleeper, &stats);
    join(scope);

    scope = tsuzuri_tz_scope_enter();
    int64_t long_start = tzr_nanotime();
    void *long_t = timer_handle(TZR_TIMER_SEND, (int64_t)10 * 1000000000);
    tzr_chan *long_c = tsuzuri_tz_timer_chan(long_t);
    /* Let the timer thread enter its 10 s wait before adding the earlier 1 ms sleep. */
    int64_t spin = tzr_nanotime();
    while (tzr_nanotime() - spin < 2000000) tzr_os_yield();
    tzr_chan *done = chan_make(8, 1);
    timer_hires_early early = { done, 0 };
    tsuzuri_tz_go(timer_hires_early_sleeper, &early);
    int64_t token = 0;
    CHECK(tsuzuri_tz_chan_recv(done, &token, 1) == TZR_OK && token == 1);
    CHECK(early.woke_at < long_start + (int64_t)10 * 1000000000);
    CHECK(tsuzuri_tz_timer_stop(long_t) == 1);
    tsuzuri_tz_timer_free(long_t);
    tsuzuri_tz_boundary_leave(scope);
    timer_chan_drop(long_c);
    free(done);
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);

    double mean_ms = stats.sum_ms / 100.0;
#if defined(_WIN32)
    int hires = atomic_load_explicit(&tzr_timer_wait.hires, memory_order_relaxed);
    if (!hires) {
        printf("timer hires: fallback, mean=%.3f ms min=%.3f ms\n", mean_ms, stats.min_ms);
        return;
    }
    CHECK_EXITED(run_child("child-hires-faults"), 56);
    printf("timer hires: hires %d, mean=%.3f ms min=%.3f ms\n", hires, mean_ms, stats.min_ms);
#else
    printf("timer hires: posix, mean=%.3f ms min=%.3f ms\n", mean_ms, stats.min_ms);
#endif
}

#if defined(_WIN32)
enum {
    HIRES_FAULT_NONE = 0,
    HIRES_FAULT_CREATE_TIMER = 1,
    HIRES_FAULT_CREATE_EVENT = 2,
    HIRES_FAULT_SET_TIMER = 3,
    HIRES_FAULT_WAIT_SINGLE = 4,
    HIRES_FAULT_LIVE_TIMER_WAIT = 5,
    HIRES_FAULT_LIVE_SYSMON_WAIT = 6,
};
static _Atomic int hires_fault_mode;
static _Atomic int hires_close_count;
static _Atomic int hires_cond_waits;
static _Atomic int hires_timer_timed_cond_waits;
static _Atomic int hires_in_unlocked_wait;
static _Atomic int hires_kick_ready;

static HANDLE hires_hook_create_timer(void) {
    if (atomic_load_explicit(&hires_fault_mode, memory_order_acquire) == HIRES_FAULT_CREATE_TIMER) {
        SetLastError(ERROR_NOT_SUPPORTED);
        return NULL;
    }
    return CreateWaitableTimerExW(NULL, NULL, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                  TIMER_MODIFY_STATE | SYNCHRONIZE);
}
static HANDLE hires_hook_create_event(void) {
    if (atomic_load_explicit(&hires_fault_mode, memory_order_acquire) == HIRES_FAULT_CREATE_EVENT) {
        SetLastError(ERROR_NOT_ENOUGH_MEMORY);
        return NULL;
    }
    return CreateEventW(NULL, FALSE, FALSE, NULL);
}
static BOOL hires_hook_set_timer(HANDLE timer, const LARGE_INTEGER *due) {
    if (atomic_load_explicit(&hires_fault_mode, memory_order_acquire) == HIRES_FAULT_SET_TIMER) {
        SetLastError(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    return SetWaitableTimerEx(timer, due, 0, NULL, NULL, NULL, 0);
}
static DWORD hires_hook_wait_single(HANDLE handle) {
    int mode = atomic_load_explicit(&hires_fault_mode, memory_order_acquire);
    if (mode == HIRES_FAULT_WAIT_SINGLE) {
        SetLastError(ERROR_INVALID_HANDLE);
        return WAIT_FAILED;
    }
    if (mode == HIRES_FAULT_LIVE_SYSMON_WAIT && handle == tzr_sysmon_wait_state.timer) {
        int expected = HIRES_FAULT_LIVE_SYSMON_WAIT;
        if (atomic_compare_exchange_strong(&hires_fault_mode, &expected, HIRES_FAULT_NONE)) {
            SetLastError(ERROR_INVALID_HANDLE);
            return WAIT_FAILED;
        }
    }
    return WaitForSingleObject(handle, INFINITE);
}
static DWORD hires_hook_wait_multiple(DWORD count, const HANDLE *handles) {
    int mode = atomic_load_explicit(&hires_fault_mode, memory_order_acquire);
    if (mode == HIRES_FAULT_LIVE_SYSMON_WAIT && count == 2 && handles[0] == tzr_sysmon_wait_state.timer) {
        int expected = HIRES_FAULT_LIVE_SYSMON_WAIT;
        if (atomic_compare_exchange_strong(&hires_fault_mode, &expected, HIRES_FAULT_NONE)) {
            SetLastError(ERROR_INVALID_HANDLE);
            return WAIT_FAILED;
        }
    }
    if (mode == HIRES_FAULT_LIVE_TIMER_WAIT
        && count == 2 && handles[0] == tzr_timer_wait.timer) {
        int expected = HIRES_FAULT_LIVE_TIMER_WAIT;
        if (atomic_compare_exchange_strong(&hires_fault_mode, &expected, HIRES_FAULT_NONE)) {
            atomic_store_explicit(&hires_in_unlocked_wait, 1, memory_order_release);
            int64_t deadline = tzr_nanotime() + (int64_t)10 * 1000000000;
            while (!atomic_load_explicit(&hires_kick_ready, memory_order_acquire)) {
                CHECK(tzr_nanotime() < deadline);
                SwitchToThread();
            }
            SetLastError(ERROR_INVALID_HANDLE);
            return WAIT_FAILED;
        }
    }
    return WaitForMultipleObjects(count, handles, FALSE, INFINITE);
}
static BOOL hires_hook_close_handle(HANDLE handle) {
    atomic_fetch_add_explicit(&hires_close_count, 1, memory_order_relaxed);
    return CloseHandle(handle);
}
static void hires_hook_cond_wait(CONDITION_VARIABLE *c, SRWLOCK *m, int64_t ns) {
    atomic_fetch_add_explicit(&hires_cond_waits, 1, memory_order_release);
    if (c == &tzr_timers.wake && ns >= 0) {
        atomic_fetch_add_explicit(&hires_timer_timed_cond_waits, 1, memory_order_release);
    }
    tzr_cond_wait_for(c, m, ns);
}

static void sysmon_fault_keeper(void *env) {
    (void)env;
    int64_t limit = tzr_nanotime() + (int64_t)10 * 1000000000;
    /* Keep at least one P in TZR_P_RUNNING (so `npidle < nprocs` even when P=2 or P=4)
     * until sysmon reaches its periodic wait, hits the injected WAIT_FAILED, and clears hires. */
    while (atomic_load_explicit(&tzr_sysmon_hires, memory_order_acquire) != 0) {
        CHECK(tzr_nanotime() < limit);
        tzr_os_yield();
    }
}

static void test_blocking_handoff(void);
static void hires_faults_body(void) {
    /* Verify the host actually supports high-resolution timers before injecting faults. */
    tzr_hires probe = {0};
    tzr_hires_init(&probe, 0);
    if (!atomic_load(&probe.hires)) ExitProcess(56);
    CloseHandle(probe.timer);

    tzr_mutex mtx = TZR_MUTEX_INIT;
    tzr_cond cond = TZR_COND_INIT;

    /* 1. CreateWaitableTimerExW failure: falls back without leaking handles. */
    atomic_store(&hires_close_count, 0);
    atomic_store(&hires_cond_waits, 0);
    atomic_store(&hires_fault_mode, HIRES_FAULT_CREATE_TIMER);
    tzr_hires h1 = {0};
    tzr_hires_init(&h1, 1);
    CHECK(h1.timer == NULL && h1.wake == NULL && atomic_load(&h1.hires) == 0);
    CHECK(atomic_load(&hires_close_count) == 0);
    tzr_mutex_lock(&mtx);
    tzr_hires_wait(&h1, &cond, &mtx, 0);
    tzr_mutex_unlock(&mtx);
    CHECK(atomic_load(&hires_cond_waits) == 1);

    /* 2. CreateEventW failure: closes the timer handle and falls back cleanly. */
    atomic_store(&hires_close_count, 0);
    atomic_store(&hires_fault_mode, HIRES_FAULT_CREATE_EVENT);
    tzr_hires h2 = {0};
    tzr_hires_init(&h2, 1);
    CHECK(h2.timer == NULL && h2.wake == NULL && atomic_load(&h2.hires) == 0);
    CHECK(atomic_load(&hires_close_count) == 1);

    /* 3. SetWaitableTimerEx failure while `m` is still held: closes timer and falls back in place. */
    atomic_store(&hires_fault_mode, HIRES_FAULT_NONE);
    tzr_hires h3 = {0};
    tzr_hires_init(&h3, 1);
    CHECK(atomic_load(&h3.hires) == 1 && h3.timer != NULL && h3.wake != NULL);
    atomic_store(&hires_close_count, 0);
    atomic_store(&hires_cond_waits, 0);
    atomic_store(&hires_fault_mode, HIRES_FAULT_SET_TIMER);
    tzr_mutex_lock(&mtx);
    tzr_hires_wait(&h3, &cond, &mtx, 0);
    tzr_mutex_unlock(&mtx);
    CHECK(h3.timer == NULL && h3.wake != NULL && atomic_load(&h3.hires) == 0);
    CHECK(atomic_load(&hires_close_count) == 1 && atomic_load(&hires_cond_waits) == 1);
    CloseHandle(h3.wake);

    /* 4. Indefinite WaitForSingleObject failure after releasing `m`: returns immediately
     * with `m` re-acquired instead of entering tzr_cond_wait_for and losing a wakeup. */
    atomic_store(&hires_fault_mode, HIRES_FAULT_NONE);
    tzr_hires h4 = {0};
    tzr_hires_init(&h4, 1);
    CHECK(atomic_load(&h4.hires) == 1);
    atomic_store(&hires_close_count, 0);
    atomic_store(&hires_cond_waits, 0);
    atomic_store(&hires_fault_mode, HIRES_FAULT_WAIT_SINGLE);
    tzr_mutex_lock(&mtx);
    tzr_hires_wait(&h4, &cond, &mtx, -1);
    tzr_mutex_unlock(&mtx);
    CHECK(h4.timer == NULL && atomic_load(&h4.hires) == 0);
    CHECK(atomic_load(&hires_close_count) == 1 && atomic_load(&hires_cond_waits) == 0);
    CloseHandle(h4.wake);

    /* 5. Live tzr_timerproc unlocked WaitForMultipleObjects failure while an earlier 1 ms
     * sleep arrives: tzr_hires_wait returns immediately so the wakeup is rechecked and not
     * stranded behind the 10 s timer, then switches permanently to condition-variable fallback. */
    atomic_store(&hires_cond_waits, 0);
    atomic_store(&hires_in_unlocked_wait, 0);
    atomic_store(&hires_kick_ready, 0);
    atomic_store(&hires_fault_mode, HIRES_FAULT_LIVE_TIMER_WAIT);

    void *scope = tsuzuri_tz_scope_enter();
    int64_t long_start = tzr_nanotime();
    void *long_t = timer_handle(TZR_TIMER_SEND, (int64_t)10 * 1000000000);
    tzr_chan *long_c = tsuzuri_tz_timer_chan(long_t);
    int64_t wait_limit = tzr_nanotime() + (int64_t)10 * 1000000000;
    while (!atomic_load_explicit(&hires_in_unlocked_wait, memory_order_acquire)) {
        CHECK(tzr_nanotime() < wait_limit);
        SwitchToThread();
    }
    tzr_chan *done = chan_make(8, 1);
    timer_hires_early early = { done, 0 };
    tsuzuri_tz_go(timer_hires_early_sleeper, &early);
    for (;;) {
        tzr_mutex_lock(&tzr_timers.wake_mutex);
        int kicked = tzr_timers.kicked;
        tzr_mutex_unlock(&tzr_timers.wake_mutex);
        if (kicked) break;
        CHECK(tzr_nanotime() < wait_limit);
        SwitchToThread();
    }
    atomic_store_explicit(&hires_kick_ready, 1, memory_order_release);

    int64_t token = 0;
    CHECK(tsuzuri_tz_chan_recv(done, &token, 1) == TZR_OK && token == 1);
    CHECK(early.woke_at < long_start + (int64_t)10 * 1000000000);
    CHECK(tsuzuri_tz_timer_stop(long_t) == 1);
    CHECK(atomic_load(&tzr_timer_wait.hires) == 0 && tzr_timer_wait.timer == NULL);
    tsuzuri_tz_timer_free(long_t);
    tsuzuri_tz_boundary_leave(scope);
    timer_chan_drop(long_c);

    /* Confirm condition-variable fallback continues waking early sleepers promptly. */
    int before_cond = atomic_load_explicit(&hires_cond_waits, memory_order_acquire);
    int before_timed = atomic_load_explicit(&hires_timer_timed_cond_waits, memory_order_acquire);
    scope = tsuzuri_tz_scope_enter();
    long_start = tzr_nanotime();
    long_t = timer_handle(TZR_TIMER_SEND, (int64_t)10 * 1000000000);
    long_c = tsuzuri_tz_timer_chan(long_t);
    int64_t fb_limit = tzr_nanotime() + (int64_t)10 * 1000000000;
    while (atomic_load_explicit(&hires_timer_timed_cond_waits, memory_order_acquire) == before_timed) {
        CHECK(tzr_nanotime() < fb_limit);
        SwitchToThread();
    }
    early.woke_at = 0;
    tsuzuri_tz_go(timer_hires_early_sleeper, &early);
    token = 0;
    CHECK(tsuzuri_tz_chan_recv(done, &token, 1) == TZR_OK && token == 1);
    CHECK(early.woke_at < long_start + (int64_t)10 * 1000000000);
    CHECK(tsuzuri_tz_timer_stop(long_t) == 1);
    CHECK(atomic_load_explicit(&hires_cond_waits, memory_order_acquire) > before_cond);
    tsuzuri_tz_timer_free(long_t);
    tsuzuri_tz_boundary_leave(scope);
    timer_chan_drop(long_c);
    free(done);
    CHECK(atomic_load(&timer_blocks) == 0 && pending_timers() == 0);

    /* 6. Live tzr_sysmon unlocked WaitForSingleObject failure falls back and still retakes P,
     * even when the child inherits multiple Ps (P=2 or P=4). */
    atomic_store(&hires_fault_mode, HIRES_FAULT_LIVE_SYSMON_WAIT);
    scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(sysmon_fault_keeper, NULL);
    join(scope);
    CHECK(atomic_load(&tzr_sysmon_hires) == 0);
    test_blocking_handoff();
    ExitProcess(56);
}
#endif

/* 26. the sync types (TZ06) */
static _Atomic uint32_t mutex32;
static int64_t mutex32_plain;
static _Atomic uint32_t mutex32_other;
static void mutex32_locker(void *env) {
    int64_t rounds = (int64_t)(intptr_t)env;
    for (int64_t i = 0; i < rounds; i++) {
        CHECK(tsuzuri_tz_mutex32_lock(&mutex32) == 0);
        CHECK(tsuzuri_tz_mutex32_lock(&mutex32) == 1); /* the same mutex again: the generated code traps */
        CHECK(tsuzuri_tz_mutex32_lock(&mutex32_other) == 0); /* another one nests */
        int64_t v = mutex32_plain;
        if (i % 16 == 0) tsuzuri_tz_yield(); /* a holder may switch away (Go's Mutex) */
        mutex32_plain = v + 1;
        tsuzuri_tz_mutex32_unlock(&mutex32_other);
        tsuzuri_tz_mutex32_unlock(&mutex32);
    }
}
static void test_mutex32(void) {
    mutex32_plain = 0;
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 16; i++) tsuzuri_tz_go(mutex32_locker, (void *)(intptr_t)1000);
    mutex32_locker((void *)(intptr_t)1000); /* the main thread too */
    join(scope);
    CHECK(mutex32_plain == 17000);
    CHECK(atomic_load(&mutex32) == 0 && tzr_current()->held_count == 0);
    /* a depth that a trap left: restore releases what was taken above it */
    int32_t depth = tsuzuri_tz_held_depth();
    CHECK(tsuzuri_tz_mutex32_lock(&mutex32) == 0);
    _Atomic uint64_t rw = 0;
    CHECK(tsuzuri_tz_rw_read_lock(&rw) == 0);
    tsuzuri_tz_held_restore(depth);
    CHECK(atomic_load(&mutex32) == 0 && atomic_load(&rw) == 0 && tsuzuri_tz_held_depth() == depth);
    printf("mutex32: ok\n");
}

/* RwMutex: 8 readers and 2 writers; a writer never sees a reader, and readers share */
static _Atomic uint64_t rw_word;
static _Atomic int64_t rw_readers, rw_writers, rw_shared, rw_violations;
static int64_t rw_value;
static void rw_reader(void *env) {
    (void)env;
    for (int i = 0; i < 1000; i++) {
        CHECK(tsuzuri_tz_rw_read_lock(&rw_word) == 0);
        CHECK(tsuzuri_tz_rw_read_lock(&rw_word) == 1); /* again in the same G: reported 6 */
        CHECK(tsuzuri_tz_rw_write_lock(&rw_word) == 1);
        int64_t now = atomic_fetch_add(&rw_readers, 1) + 1;
        if (now > 1) atomic_fetch_add(&rw_shared, 1);
        if (atomic_load(&rw_writers) != 0) atomic_fetch_add(&rw_violations, 1);
        if (i % 64 == 0) tsuzuri_tz_yield();
        atomic_fetch_sub(&rw_readers, 1);
        tsuzuri_tz_rw_read_unlock(&rw_word);
    }
}
static void rw_writer(void *env) {
    (void)env;
    for (int i = 0; i < 1000; i++) {
        CHECK(tsuzuri_tz_rw_write_lock(&rw_word) == 0);
        CHECK(tsuzuri_tz_rw_read_lock(&rw_word) == 1);
        if (atomic_fetch_add(&rw_writers, 1) != 0 || atomic_load(&rw_readers) != 0) atomic_fetch_add(&rw_violations, 1);
        rw_value++;
        if (i % 64 == 0) tsuzuri_tz_yield();
        atomic_fetch_sub(&rw_writers, 1);
        tsuzuri_tz_rw_write_unlock(&rw_word);
    }
}
static void test_rwmutex(void) {
    rw_value = 0;
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 8; i++) tsuzuri_tz_go(rw_reader, NULL);
    for (int i = 0; i < 2; i++) tsuzuri_tz_go(rw_writer, NULL);
    join(scope);
    CHECK(atomic_load(&rw_violations) == 0);
    CHECK(rw_value == 2000);
    CHECK(atomic_load(&rw_word) == 0);
    printf("rwmutex: ok (%lld shared reads)\n", (long long)atomic_load(&rw_shared));
}

/* Writer preference with two writers queued: a reader that comes while they wait goes after both,
 * also after the first one has taken the lock and let it go. */
static _Atomic uint64_t pref_word;
static int pref_order[3];
static _Atomic int pref_count;
static void pref_writer(void *env) {
    CHECK(tsuzuri_tz_rw_write_lock(&pref_word) == 0);
    pref_order[atomic_fetch_add(&pref_count, 1)] = (int)(intptr_t)env;
    tsuzuri_tz_rw_write_unlock(&pref_word);
}
static void pref_reader(void *env) {
    (void)env;
    CHECK(tsuzuri_tz_rw_read_lock(&pref_word) == 0);
    pref_order[atomic_fetch_add(&pref_count, 1)] = 0;
    tsuzuri_tz_rw_read_unlock(&pref_word);
}
static void test_rw_writers_first(void) {
    for (int round = 0; round < 20; round++) {
        atomic_store(&pref_count, 0);
        CHECK(tsuzuri_tz_rw_read_lock(&pref_word) == 0);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(pref_writer, (void *)(intptr_t)1);
        tsuzuri_tz_go(pref_writer, (void *)(intptr_t)2);
        while ((atomic_load(&pref_word) & TZR_RW_WAITERS) != 2 * TZR_RW_WAITER) CHECK(tsuzuri_tz_sleep(100000) == 0);
        tsuzuri_tz_go(pref_reader, NULL);
        CHECK(tsuzuri_tz_sleep(1000000) == 0);
        tsuzuri_tz_rw_read_unlock(&pref_word);
        join(scope);
        CHECK(atomic_load(&pref_count) == 3 && pref_order[2] == 0);
        CHECK(atomic_load(&pref_word) == 0);
    }
    printf("rw writers first: ok\n");
}

/* Once: 16 callers at once, the function runs once and everyone returns after it */
static _Atomic uint64_t once_word;
static _Atomic int64_t once_runs, once_after;
static void once_caller(void *env) {
    (void)env;
    int32_t status = tsuzuri_tz_once_begin(&once_word);
    CHECK(status == 0 || status == 1);
    if (status == 1) {
        for (int i = 0; i < 100; i++) tsuzuri_tz_yield(); /* the others wait meanwhile */
        atomic_fetch_add(&once_runs, 1);
        tsuzuri_tz_once_end(&once_word);
    }
    if (atomic_load(&once_runs) == 1) atomic_fetch_add(&once_after, 1);
}
static void test_once(void) {
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 16; i++) tsuzuri_tz_go(once_caller, NULL);
    join(scope);
    CHECK(atomic_load(&once_runs) == 1 && atomic_load(&once_after) == 16);
    CHECK(tsuzuri_tz_once_begin(&once_word) == 0);
    printf("once: ok\n");
}

/* Cond: a queue that consumers wait on until it is not empty */
static _Atomic uint32_t cond_mutex;
static _Atomic uint64_t cond_sequence;
static int64_t cond_queue, cond_taken;
static void cond_consumer(void *env) {
    (void)env;
    for (int i = 0; i < 250; i++) {
        CHECK(tsuzuri_tz_mutex32_lock(&cond_mutex) == 0);
        while (cond_queue == 0) {
            uint64_t observed = atomic_load(&cond_sequence);
            CHECK(tsuzuri_tz_cond_wait(&cond_sequence, &cond_mutex, observed) == 0);
        }
        cond_queue--;
        cond_taken++;
        tsuzuri_tz_mutex32_unlock(&cond_mutex);
    }
}
static void cond_producer(void *env) {
    (void)env;
    for (int i = 0; i < 500; i++) {
        CHECK(tsuzuri_tz_mutex32_lock(&cond_mutex) == 0);
        cond_queue++;
        tsuzuri_tz_mutex32_unlock(&cond_mutex);
        tsuzuri_tz_cond_wake(&cond_sequence, i % 2 ? 1 : -1);
        if (i % 8 == 0) tsuzuri_tz_yield();
    }
}
static void test_cond(void) {
    cond_queue = cond_taken = 0;
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 4; i++) tsuzuri_tz_go(cond_consumer, NULL);
    for (int i = 0; i < 2; i++) tsuzuri_tz_go(cond_producer, NULL);
    join(scope);
    CHECK(cond_taken == 1000 && cond_queue == 0);
    printf("cond: ok\n");
}

/* Semaphore: capacity 3 and 20 tzroutines; at most 3 hold a weight at once */
static _Atomic uint64_t sem_word;
static _Atomic int64_t sem_inside, sem_most;
static void sem_worker(void *env) {
    (void)env;
    for (int i = 0; i < 100; i++) {
        CHECK(tsuzuri_tz_sem_acquire(&sem_word, 1, 1) == 0);
        int64_t now = atomic_fetch_add(&sem_inside, 1) + 1;
        for (int64_t most = atomic_load(&sem_most); now > most && !atomic_compare_exchange_weak(&sem_most, &most, now);) {
        }
        tsuzuri_tz_yield();
        atomic_fetch_sub(&sem_inside, 1);
        CHECK(tsuzuri_tz_sem_release(&sem_word, 1, 3) == 0);
    }
}
static void test_semaphore(void) {
    atomic_store(&sem_word, 3);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 20; i++) tsuzuri_tz_go(sem_worker, NULL);
    join(scope);
    CHECK(atomic_load(&sem_most) <= 3 && atomic_load(&sem_most) >= 1);
    CHECK(atomic_load(&sem_word) == 3);
    CHECK(tsuzuri_tz_sem_acquire(&sem_word, 2, 0) == 0);
    CHECK(tsuzuri_tz_sem_acquire(&sem_word, 2, 0) == 1); /* only 1 left: try_acquire fails */
    CHECK(tsuzuri_tz_sem_release(&sem_word, 2, 3) == 0);
    CHECK(tsuzuri_tz_sem_release(&sem_word, 1, 3) == 1); /* more than it acquired: reported 7 */
    printf("semaphore: ok (at most %lld)\n", (long long)atomic_load(&sem_most));
}

/* ---------------------------------------------------------------- contexts (TZ07) */

static _Atomic int64_t ctx_blocks;
static void *ctx_block(void) {
    atomic_fetch_add(&ctx_blocks, 1);
    void *block = calloc(1, sizeof(tzr_chan));
    CHECK(block != NULL);
    return block;
}
static void ctx_block_free(void *block) {
    atomic_fetch_sub(&ctx_blocks, 1);
    free(block);
}
static void *ctx_new(void *parent, int64_t deadline) {
    return tsuzuri_tz_ctx_new(parent, deadline, ctx_block(), ctx_block_free);
}
/* The drop of a handle of a done channel, as the generated code's. */
static void ctx_done_drop(tzr_chan *c) {
    if (tsuzuri_tz_chan_release(c)) ctx_block_free(c);
}
/* Whether the done channel is closed, without waiting. */
static int ctx_closed(void *ctx) {
    tzr_chan *done = tsuzuri_tz_ctx_done(ctx);
    unsigned char unit = 0;
    int closed = tsuzuri_tz_chan_recv(done, &unit, 0) == TZR_CLOSED;
    ctx_done_drop(done);
    return closed;
}
static void ctx_waiter(void *env) {
    unsigned char unit = 0;
    CHECK(tsuzuri_tz_chan_recv(env, &unit, 1) == TZR_CLOSED);
    ctx_done_drop(env);
    atomic_fetch_add(&counter, 1);
}

/* A cancel closes the done channels of the context and every descendant with its reason, wakes
 * the tzroutines that wait on them and leaves the rest of the tree; a second cancel keeps the
 * reason; a child of a cancelled context starts cancelled; a chain of 100,000 is cancelled and
 * freed without recursion. */
static void test_context_tree(void) {
    atomic_store(&counter, 0);
    void *scope = tsuzuri_tz_scope_enter();
    void *root = ctx_new(NULL, INT64_MAX);
    void *a = ctx_new(root, INT64_MAX);
    void *b = ctx_new(a, INT64_MAX);
    void *c = ctx_new(b, INT64_MAX);
    void *other = ctx_new(root, INT64_MAX);
    void *watched[3] = {a, b, c};
    for (int i = 0; i < 3; i++)
        for (int j = 0; j < 4; j++) tsuzuri_tz_go(ctx_waiter, tsuzuri_tz_ctx_done(watched[i]));
    CHECK(tsuzuri_tz_ctx_err(c) == 0 && !ctx_closed(c));
    tsuzuri_tz_ctx_cancel(a);
    join(scope);
    CHECK(atomic_load(&counter) == 12);
    CHECK(tsuzuri_tz_ctx_err(a) == 1 && tsuzuri_tz_ctx_err(b) == 1 && tsuzuri_tz_ctx_err(c) == 1);
    CHECK(ctx_closed(a) && ctx_closed(b) && ctx_closed(c));
    CHECK(tsuzuri_tz_ctx_err(root) == 0 && tsuzuri_tz_ctx_err(other) == 0 && !ctx_closed(other));
    tsuzuri_tz_ctx_cancel(root); /* a root is never cancelled */
    CHECK(tsuzuri_tz_ctx_err(root) == 0 && !ctx_closed(root) && tsuzuri_tz_ctx_err(other) == 0);
    tsuzuri_tz_ctx_cancel(c);
    CHECK(tsuzuri_tz_ctx_err(c) == 1);
    void *late = ctx_new(b, INT64_MAX);
    CHECK(tsuzuri_tz_ctx_err(late) == 1 && ctx_closed(late));
    CHECK(tsuzuri_tz_ctx_deadline(root) == INT64_MAX && tsuzuri_tz_ctx_deadline(late) == INT64_MAX);
    void *contexts[6] = {root, a, b, c, other, late};
    for (int i = 0; i < 6; i++) tsuzuri_tz_ctx_release(contexts[i]);
    enum { DEPTH = 100000 };
    void **chain = malloc(DEPTH * sizeof *chain);
    CHECK(chain != NULL);
    chain[0] = ctx_new(NULL, INT64_MAX);
    for (int i = 1; i < DEPTH; i++) chain[i] = ctx_new(chain[i - 1], INT64_MAX);
    tsuzuri_tz_ctx_cancel(chain[1]);
    CHECK(tsuzuri_tz_ctx_err(chain[DEPTH - 1]) == 1 && tsuzuri_tz_ctx_err(chain[0]) == 0);
    for (int i = 0; i < DEPTH; i++) tsuzuri_tz_ctx_release(chain[i]); /* the parents first */
    free(chain);
    CHECK(atomic_load(&ctx_blocks) == 0);
    printf("context tree: ok\n");
}

/* A deadline cancels with reason 2, not before it; a child inherits an earlier deadline of its
 * parent; a deadline that has passed cancels at once; the drop of the last handle stops a pending
 * deadline. */
static void test_context_deadline(void) {
    void *scope = tsuzuri_tz_scope_enter();
    void *root = ctx_new(NULL, INT64_MAX);
    int64_t start = tzr_nanotime();
    void *timed = tsuzuri_tz_ctx_timeout(root, 20000000, ctx_block(), ctx_block_free);
    CHECK(tsuzuri_tz_ctx_deadline(timed) >= start + 20000000);
    void *child = ctx_new(timed, INT64_MAX - 1);
    CHECK(tsuzuri_tz_ctx_deadline(child) == tsuzuri_tz_ctx_deadline(timed));
    tzr_chan *done = tsuzuri_tz_ctx_done(child);
    unsigned char unit = 0;
    CHECK(tsuzuri_tz_chan_recv(done, &unit, 1) == TZR_CLOSED);
    CHECK(tzr_nanotime() - start >= 20000000);
    CHECK(tsuzuri_tz_ctx_err(timed) == 2 && tsuzuri_tz_ctx_err(child) == 2);
    ctx_done_drop(done);
    void *past = ctx_new(root, 0);
    CHECK(tsuzuri_tz_ctx_err(past) == 2 && ctx_closed(past));
    void *saturated = tsuzuri_tz_ctx_timeout(root, INT64_MAX, ctx_block(), ctx_block_free);
    CHECK(tsuzuri_tz_ctx_deadline(saturated) == INT64_MAX - 1 && tsuzuri_tz_ctx_err(saturated) == 0);
    void *contexts[4] = {timed, child, past, saturated};
    for (int i = 0; i < 4; i++) tsuzuri_tz_ctx_release(contexts[i]);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(pending_timers() == 0);
    /* in a fresh boundary, so that no deadline above is still being stopped */
    scope = tsuzuri_tz_scope_enter();
    void *distant = ctx_new(root, tzr_nanotime() + 3600 * (int64_t)1000000000);
    CHECK(pending_timers() == 1);
    tsuzuri_tz_ctx_release(distant);
    CHECK(pending_timers() == 0);
    tsuzuri_tz_ctx_release(root);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&ctx_blocks) == 0 && pending_timers() == 0);
    printf("context deadline: ok\n");
}

/* A child keeps its parent: the parent's handles may go first. A context whose deadline pends at
 * the end of its boundary has the deadline stopped there, and its handles still work. */
static void test_context_release(void) {
    void *scope = tsuzuri_tz_scope_enter();
    void *root = ctx_new(NULL, INT64_MAX);
    void *parent = ctx_new(root, INT64_MAX);
    void *child = ctx_new(parent, INT64_MAX);
    void *shared = parent;
    tsuzuri_tz_ctx_share(shared);
    tsuzuri_tz_ctx_release(root);
    tsuzuri_tz_ctx_release(parent);
    tsuzuri_tz_ctx_cancel(shared);
    CHECK(tsuzuri_tz_ctx_err(child) == 1);
    tsuzuri_tz_ctx_release(shared);
    tsuzuri_tz_ctx_release(child);
    CHECK(atomic_load(&ctx_blocks) == 0);
    root = ctx_new(NULL, INT64_MAX);
    void *timed = ctx_new(root, tzr_nanotime() + 3600 * (int64_t)1000000000);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(pending_timers() == 0 && tsuzuri_tz_ctx_err(timed) == 0);
    tsuzuri_tz_ctx_cancel(timed);
    CHECK(tsuzuri_tz_ctx_err(timed) == 1);
    tsuzuri_tz_ctx_release(timed);
    tsuzuri_tz_ctx_release(root);
    CHECK(atomic_load(&ctx_blocks) == 0);
    printf("context release: ok\n");
}

/* 10,000 children with a deadline of 1 ms, released at once, while their timers fire. */
static void test_context_deadline_race(void) {
    void *scope = tsuzuri_tz_scope_enter();
    void *root = ctx_new(NULL, INT64_MAX);
    for (int i = 0; i < 10000; i++) {
        void *child = tsuzuri_tz_ctx_timeout(root, (int64_t)(i % 5) * 250000, ctx_block(), ctx_block_free);
        if (i % 7 == 0) tsuzuri_tz_ctx_cancel(child);
        tsuzuri_tz_ctx_release(child);
    }
    tsuzuri_tz_ctx_release(root);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(pending_timers() == 0);
    while (atomic_load(&ctx_blocks) != 0) CHECK(tsuzuri_tz_sleep(1000000) == 0);
    printf("context deadline race: ok\n");
}

/* A deadline that expires as its boundary ends counts in the boundary until its cancel and its
 * reference are over: right after the end of the boundary, only the root's block is left. */
static void test_context_expire_boundary(void) {
    void *root = ctx_new(NULL, INT64_MAX);
    for (int round = 0; round < 2000; round++) {
        void *scope = tsuzuri_tz_scope_enter();
        void *child = tsuzuri_tz_ctx_timeout(root, (int64_t)(round % 4) * 50000, ctx_block(), ctx_block_free);
        if (round % 2) CHECK(tsuzuri_tz_sleep((int64_t)(round % 3) * 50000) == 0);
        tsuzuri_tz_ctx_release(child);
        tsuzuri_tz_boundary_leave(scope);
        CHECK(atomic_load(&ctx_blocks) == 1);
    }
    tsuzuri_tz_ctx_release(root);
    CHECK(atomic_load(&ctx_blocks) == 0 && pending_timers() == 0);
    printf("context expire boundary: ok\n");
}

/* Context.after_func: the function runs on a new tzroutine once the context is cancelled (at once
 * when it has ended), never when stopped first; a function that never ran is dropped by the drop
 * of its handle or the end of its boundary. A dormant function is no pending timer. */
static void test_context_after(void) {
    atomic_store(&func_runs, 0);
    atomic_store(&func_drops, 0);
    void *scope = tsuzuri_tz_scope_enter();
    void *root = ctx_new(NULL, INT64_MAX);
    void *ctx = ctx_new(root, INT64_MAX);
    void *after = tsuzuri_tz_ctx_after(ctx, timer_block(), timer_block_free, func_run, func_drop, &func_runs);
    void *stopped = tsuzuri_tz_ctx_after(ctx, timer_block(), timer_block_free, func_run, func_drop, &func_runs);
    CHECK(pending_timers() == 0);
    CHECK(tsuzuri_tz_ctx_stop_after(stopped) == 1 && tsuzuri_tz_ctx_stop_after(stopped) == 0);
    tsuzuri_tz_ctx_cancel(ctx);
    while (atomic_load(&func_runs) == 0) CHECK(tsuzuri_tz_sleep(1000000) == 0);
    CHECK(tsuzuri_tz_ctx_stop_after(after) == 0);
    void *ended = tsuzuri_tz_ctx_after(ctx, timer_block(), timer_block_free, func_run, func_drop, &func_runs);
    while (atomic_load(&func_runs) == 1) CHECK(tsuzuri_tz_sleep(1000000) == 0);
    tsuzuri_tz_ctx_free_after(after);
    tsuzuri_tz_ctx_free_after(stopped);
    tsuzuri_tz_ctx_free_after(ended);
    CHECK(atomic_load(&func_runs) == 2 && atomic_load(&func_drops) == 1);
    void *waiting = tsuzuri_tz_ctx_after(root, timer_block(), timer_block_free, func_run, func_drop, &func_runs);
    tsuzuri_tz_ctx_release(ctx);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&func_runs) == 2 && atomic_load(&func_drops) == 2);
    tsuzuri_tz_ctx_cancel(root); /* after the boundary: the function was dropped there */
    tsuzuri_tz_ctx_free_after(waiting);
    tsuzuri_tz_ctx_release(root);
    CHECK(atomic_load(&func_runs) == 2 && atomic_load(&func_drops) == 2);
    CHECK(atomic_load(&ctx_blocks) == 0 && atomic_load(&timer_blocks) == 0 && pending_timers() == 0);
    printf("context after: ok\n");
}

/* ---------------------------------------------------------------- Parallel and Routine.scope (TZ11) */

/* tsuzuri_tz_parallel calls every index once, from a pseudo-G and from a tzroutine, with any number
 * of Ps; a nested call inside a callback works on its own; inside a trap boundary (TZ12) the caller
 * calls every index itself, in order, and no helper tzroutine starts. */
enum { CLAIMS_MAX = 10000 };
static _Atomic int64_t claims[CLAIMS_MAX];
static void claim(void *ctx, uint64_t i) {
    CHECK(ctx == claims && i < CLAIMS_MAX);
    atomic_fetch_add(&claims[i], 1);
}
static void check_claims(uint64_t n) {
    for (uint64_t i = 0; i < CLAIMS_MAX; i++) CHECK(atomic_load(&claims[i]) == (i < n ? 1 : 0));
    for (uint64_t i = 0; i < CLAIMS_MAX; i++) atomic_store(&claims[i], 0);
}
static void claims_routine(void *env) {
    uint64_t n = (uint64_t)(uintptr_t)env;
    CHECK(tsuzuri_tz_parallel(claim, claims, n) == 0);
    check_claims(n);
}
static _Atomic int64_t nested_total;
static void nested_inner(void *ctx, uint64_t i) {
    (void)ctx;
    atomic_fetch_add(&nested_total, (int64_t)i + 1);
}
static void nested_outer(void *ctx, uint64_t i) {
    (void)ctx;
    (void)i;
    CHECK(tsuzuri_tz_parallel(nested_inner, NULL, 100) == 0);
}
typedef struct {
    uint64_t n;
    _Atomic uint64_t next;
    _Atomic uint64_t active;
    _Atomic uint64_t seen[256];
} worker_claim_ctx;
static void worker_claim(void *raw, uint64_t worker_id) {
    worker_claim_ctx *c = raw;
    CHECK(worker_id < 256);
    CHECK(atomic_fetch_add(&c->seen[worker_id], 1) == 0);
    uint64_t i = atomic_fetch_add_explicit(&c->next, 1, memory_order_relaxed);
    if (i >= c->n) return;
    atomic_fetch_add(&c->active, 1);
    do {
        claim(claims, i);
    } while ((i = atomic_fetch_add_explicit(&c->next, 1, memory_order_relaxed)) < c->n);
}
#if !defined(_WIN32)
static void *test_owner(void) { return &nested_total; }
static _Atomic int64_t ordered_next;
static pthread_t ordered_thread;
/* Inside a trap boundary every index runs on the calling thread, in order (no helper). */
static void ordered(void *ctx, uint64_t i) {
    CHECK(ctx == claims && (int64_t)i == atomic_fetch_add(&ordered_next, 1));
    CHECK(pthread_equal(pthread_self(), ordered_thread));
    claim(ctx, i);
}
static void worker_claim_boundary(void *raw, uint64_t worker_id) {
    CHECK(worker_id == 0);
    CHECK(pthread_equal(pthread_self(), ordered_thread));
    worker_claim(raw, worker_id);
}
#endif
static void test_parallel(void) {
    uint64_t sizes[] = {0, 1, 7, 10000};
    for (int k = 0; k < 4; k++) {
        CHECK(tsuzuri_tz_parallel(claim, claims, sizes[k]) == 0);
        check_claims(sizes[k]);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(claims_routine, (void *)(uintptr_t)sizes[k]);
        join(scope);
    }
    atomic_store(&nested_total, 0);
    CHECK(tsuzuri_tz_parallel(nested_outer, NULL, 16) == 0);
    CHECK(atomic_load(&nested_total) == 16 * 5050);
#if !defined(_WIN32)
    tsuzuri_trap_hooks.owner = test_owner;
    atomic_store(&ordered_next, 0);
    ordered_thread = pthread_self();
    CHECK(tsuzuri_tz_parallel(ordered, claims, 50) == 0);
    CHECK(atomic_load(&ordered_next) == 50);
    tsuzuri_trap_hooks.owner = NULL;
    check_claims(50);
#endif
    /* F22: tsuzuri_tz_parallel_worker launches min(n, P) workers with unique worker_ids and
     * honors the trap boundary (1 worker on calling thread). */
    worker_claim_ctx wctx;
    uint64_t wsizes[] = {0, 1, 7, 1000};
    int64_t limit = tsuzuri_tz_parallel_worker_limit();
    CHECK(limit >= 1 && limit <= 256);
    for (int k = 0; k < 4; k++) {
        wctx.n = wsizes[k];
        atomic_store(&wctx.next, 0);
        atomic_store(&wctx.active, 0);
        for (int s = 0; s < 256; s++) atomic_store(&wctx.seen[s], 0);
        CHECK(tsuzuri_tz_parallel_worker(worker_claim, &wctx, wsizes[k]) == 0);
        check_claims(wsizes[k]);
        uint64_t max_w = wsizes[k] < (uint64_t)limit ? wsizes[k] : (uint64_t)limit;
        uint64_t act = atomic_load(&wctx.active);
        if (wsizes[k] == 0) {
            CHECK(act == 0);
        } else {
            CHECK(act >= 1 && act <= max_w);
            for (uint64_t s = 0; s < max_w; s++) CHECK(atomic_load(&wctx.seen[s]) <= 1);
        }
    }
#if !defined(_WIN32)
    tsuzuri_trap_hooks.owner = test_owner;
    CHECK(tsuzuri_tz_parallel_worker_limit() == 1);
    wctx.n = 50;
    atomic_store(&wctx.next, 0);
    atomic_store(&wctx.active, 0);
    for (int s = 0; s < 256; s++) atomic_store(&wctx.seen[s], 0);
    ordered_thread = pthread_self();
    CHECK(tsuzuri_tz_parallel_worker(worker_claim_boundary, &wctx, 50) == 0);
    tsuzuri_trap_hooks.owner = NULL;
    CHECK(atomic_load(&wctx.active) == 1);
    CHECK(atomic_load(&wctx.seen[0]) == 1);
    check_claims(50);
#endif
    printf("parallel: ok\n");
}

/* Routine.scope: every child runs once on its own tzroutine and may wait for the others: 64
 * children pass a value around a ring of channels, which needs them all at once (with one P too). */
enum { RING = 64 };
static tzr_chan *ring[RING];
static int64_t ring_seen[RING];
static void ring_child(void *ctx, uint64_t i) {
    CHECK(ctx == ring);
    int64_t v = 0;
    if (i == 0) {
        v = 1;
        CHECK(tsuzuri_tz_chan_send(ring[1], &v, 1) == TZR_OK);
        CHECK(tsuzuri_tz_chan_recv(ring[0], &v, 1) == TZR_OK);
    } else {
        CHECK(tsuzuri_tz_chan_recv(ring[i], &v, 1) == TZR_OK);
        v++;
        CHECK(tsuzuri_tz_chan_send(ring[(i + 1) % RING], &v, 1) == TZR_OK);
    }
    ring_seen[i] = v;
}
static void scope_spawner(void *ctx, uint64_t i) {
    (void)ctx;
    tsuzuri_tz_go(incr, (void *)(uintptr_t)(i + 1));
}
static void scope_burst_task(void *ctx, uint64_t i) {
    _Atomic int64_t *acc = (_Atomic int64_t *)ctx;
    uint64_t state = (i + 1) * 0x9E3779B97F4A7C15ULL;
    for (int step = 0; step < 64; step++) {
        state = (state ^ (state >> 13)) * 6364136223846793005ULL + 1442695040888963407ULL;
    }
    atomic_fetch_add_explicit(acc, (int64_t)(i + 1 + (state & 0)), memory_order_relaxed);
}
static void test_scope_run(void) {
    for (int i = 0; i < RING; i++) ring[i] = chan_make(sizeof(int64_t), 0);
    int32_t rc = tsuzuri_tz_scope_run(ring_child, ring, RING);
    CHECK(rc == 0);
    CHECK(ring_seen[0] == RING);
    for (int i = 1; i < RING; i++) CHECK(ring_seen[i] == i + 1);
    for (int i = 0; i < RING; i++) {
        int32_t rel = tsuzuri_tz_chan_release(ring[i]);
        CHECK(rel == 1);
        free(ring[i]);
    }
    rc = tsuzuri_tz_scope_run(ring_child, ring, 0);
    CHECK(rc == 0);
    /* the call waits for what the children spawned too */
    atomic_store(&counter, 0);
    rc = tsuzuri_tz_scope_run(scope_spawner, NULL, 100);
    CHECK(rc == 0);
    CHECK(atomic_load(&counter) == 5050);
    /* PR46: back-to-back Routine.scope bursts exercise bounded pre-park pause-spin on multicore
     * and immediate bypass on nprocs == 1, then drain nparkspin / nmspinning cleanly when idle. */
    _Atomic int64_t burst_sum = 0;
    for (int round = 0; round < 64; round++) {
        rc = tsuzuri_tz_scope_run(scope_burst_task, &burst_sum, 16);
        CHECK(rc == 0);
        if (tzr_sched.nprocs <= 1) {
            int single_spin = atomic_load_explicit(&tzr_sched.nparkspin, memory_order_acquire);
            CHECK(single_spin == 0);
        }
    }
    CHECK(atomic_load_explicit(&burst_sum, memory_order_acquire) == 64 * 136);
    double t = seconds();
    int park_spin = 0;
    while ((park_spin = atomic_load_explicit(&tzr_sched.nparkspin, memory_order_acquire)) != 0
           && seconds() - t < 10.0) {
        tzr_os_yield();
    }
    CHECK(park_spin == 0);
    int spinning = 0;
    while ((spinning = atomic_load_explicit(&tzr_sched.nmspinning, memory_order_acquire)) != 0
           && seconds() - t < 10.0) {
        tzr_os_yield();
    }
    CHECK(spinning == 0);
    printf("scope run: ok\n");
}

/* 30. blocking calls (TZ08): a G in a blocking call lets sysmon give its P away, takes a P again
 * after the call, keeps the deadlock detector from judging while it is in the call, and stays on its
 * thread in a callback of the call and in Routine.with_locked_thread. */
static void block_ms(int ms) {
#if defined(_WIN32)
    Sleep((DWORD)ms);
#else
    struct timespec t = {ms / 1000, (long)(ms % 1000) * 1000000L};
    while (nanosleep(&t, &t) != 0) {
    }
#endif
}
#if defined(_WIN32)
typedef DWORD thread_id;
static thread_id this_thread(void) { return GetCurrentThreadId(); }
static int same_thread(thread_id a, thread_id b) { return a == b; }
#else
typedef pthread_t thread_id;
static thread_id this_thread(void) { return pthread_self(); }
static int same_thread(thread_id a, thread_id b) { return pthread_equal(a, b); }
#endif
static _Atomic int64_t handoff_order;
static _Atomic int64_t handoff_slept_at, handoff_rounds_at;
static _Atomic int handoff_inside, handoff_released;
/* Stays in its blocking call until `flag` is set, with a watchdog that fails a hang. */
static void block_until(_Atomic int *flag) {
    double t = seconds();
    while (!atomic_load(flag)) {
        CHECK(seconds() - t < 60.0);
        block_ms(1);
    }
}
static void handoff_sleeper(void *env) {
    (void)env;
    tsuzuri_tz_blocking_enter();
    atomic_store(&handoff_inside, 1);
    block_until(&handoff_released); /* the round trips must run meanwhile, on the P that it gave up */
    tsuzuri_tz_blocking_exit();
    atomic_store(&handoff_slept_at, atomic_fetch_add(&handoff_order, 1) + 1);
}
static void handoff_pinger(void *env) {
    pingpong *pp = env;
    pinger(pp);
    atomic_store(&handoff_rounds_at, atomic_fetch_add(&handoff_order, 1) + 1);
    atomic_store(&handoff_released, 1);
}
static void test_blocking_handoff(void) {
    pingpong pp = {chan_make(8, 0), chan_make(8, 0), 1000};
    atomic_store(&handoff_order, 0);
    atomic_store(&handoff_inside, 0);
    atomic_store(&handoff_released, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(handoff_sleeper, NULL);
    while (!atomic_load(&handoff_inside)) tzr_os_yield();
    tsuzuri_tz_go(ponger, &pp);
    tsuzuri_tz_go(handoff_pinger, &pp);
    join(scope);
    /* the 1,000 round trips ran on the P that the sleeper's call gave up, even with one P */
    CHECK(atomic_load(&handoff_rounds_at) == 1 && atomic_load(&handoff_slept_at) == 2);
    free(pp.ping);
    free(pp.pong);
    printf("blocking handoff: ok\n");
}

static _Atomic int64_t reacquire_rounds;
static _Atomic int reacquire_stop;
static _Atomic int64_t reacquire_seen[2];
static void reacquire_spinner(void *env) {
    (void)env;
    while (!atomic_load(&reacquire_stop)) {
        atomic_fetch_add(&reacquire_rounds, 1);
        tsuzuri_tz_yield();
    }
}
static void reacquire_blocker(void *env) {
    int which = (int)(intptr_t)env;
    for (int i = 0; i < 4; i++) {
        int64_t before = atomic_load(&reacquire_rounds);
        tsuzuri_tz_blocking_enter();
        /* the spinner runs while this G is in its call: it waits until it has (a watchdog fails a hang) */
        double t = seconds();
        while (atomic_load(&reacquire_rounds) == before) {
            CHECK(seconds() - t < 60.0);
            block_ms(1);
        }
        tsuzuri_tz_blocking_exit();
        /* back with a P: the G goes on here */
        atomic_fetch_add(&reacquire_seen[which], atomic_load(&reacquire_rounds) - before);
        tsuzuri_tz_yield();
    }
}
static void reacquire_root(void *env) {
    (void)env;
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(reacquire_blocker, (void *)(intptr_t)0);
    tsuzuri_tz_go(reacquire_blocker, (void *)(intptr_t)1);
    CHECK(tsuzuri_tz_scope_leave(scope) == 0);
    atomic_store(&reacquire_stop, 1);
}
static void test_blocking_reacquire(void) {
    atomic_store(&reacquire_rounds, 0);
    atomic_store(&reacquire_stop, 0);
    atomic_store(&reacquire_seen[0], 0);
    atomic_store(&reacquire_seen[1], 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(reacquire_spinner, NULL);
    tsuzuri_tz_go(reacquire_root, NULL);
    join(scope);
    /* the spinner ran while each blocker was in its calls */
    CHECK(atomic_load(&reacquire_seen[0]) > 0 && atomic_load(&reacquire_seen[1]) > 0);
    CHECK(atomic_load(&tzr_sched.nmsys) == 0);
    printf("blocking reacquire: ok\n");
}

/* A G in a blocking call may wake the others when it returns: everybody else waiting is no deadlock. */
static void late_sender(void *env) {
    tsuzuri_tz_blocking_enter();
    block_ms(100);
    tsuzuri_tz_blocking_exit();
    int64_t v = 5;
    CHECK(tsuzuri_tz_chan_send(env, &v, 1) == TZR_OK);
}
static void early_receiver(void *env) {
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(env, &v, 1) == TZR_OK && v == 5);
}
static void test_blocking_deadlock(void) {
    tzr_chan *c = chan_make(8, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(early_receiver, c);
    tsuzuri_tz_go(early_receiver, c);
    tsuzuri_tz_go(late_sender, c);
    tsuzuri_tz_go(late_sender, c);
    join(scope);
    free(c);
    printf("blocking deadlock: ok\n");
}

/* W34: short blocking calls (5 ms, below the default Windows ~15.6 ms timer tick) still let
 * sysmon retake the P when the OS high-resolution waitable timer is available. */
static _Atomic int64_t short_call_rounds;
static _Atomic int short_call_stop;
static _Atomic int short_call_progressed;
static void short_call_spinner(void *env) {
    (void)env;
    while (!atomic_load(&short_call_stop)) {
        atomic_fetch_add(&short_call_rounds, 1);
        tsuzuri_tz_yield();
    }
}
static void short_call_blocker(void *env) {
    (void)env;
    tsuzuri_tz_yield();
    for (int i = 0; i < 40; i++) {
        int64_t before = atomic_load_explicit(&short_call_rounds, memory_order_acquire);
        int64_t start = tzr_nanotime();
        tsuzuri_tz_blocking_enter();
        while (tzr_nanotime() - start < 5000000) {}
        int64_t during = atomic_load_explicit(&short_call_rounds, memory_order_acquire);
        tsuzuri_tz_blocking_exit();
        if (during > before) {
            atomic_fetch_add(&short_call_progressed, 1);
        }
        tsuzuri_tz_yield();
    }
    atomic_store(&short_call_stop, 1);
}
static void test_blocking_short_calls(void) {
    atomic_store(&short_call_rounds, 0);
    atomic_store(&short_call_stop, 0);
    atomic_store(&short_call_progressed, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(short_call_spinner, NULL);
    tsuzuri_tz_go(short_call_blocker, NULL);
    join(scope);
    int progressed = atomic_load(&short_call_progressed);
#if defined(_WIN32)
    if (!atomic_load_explicit(&tzr_sysmon_hires, memory_order_relaxed)) {
        printf("blocking short calls: %d/40 calls saw the other tzroutine (fallback)\n", progressed);
        return;
    }
    CHECK(progressed >= 1);
    printf("blocking short calls: %d/40 calls saw the other tzroutine (high-resolution timer)\n", progressed);
#else
    CHECK(progressed >= 1);
    printf("blocking short calls: %d/40 calls saw the other tzroutine\n", progressed);
#endif
}

/* A callback of a blocking call runs on the G with a P again, and a wait in it keeps the G on the
 * thread that has the host's frames; the call goes on after the callback. */
static _Atomic int64_t callback_got;
static void callback_body(tzr_chan *c) {
    thread_id before = this_thread();
    int32_t depth = tsuzuri_tz_callback_enter();
    CHECK(depth == 1);
    for (int64_t i = 1; i <= 20; i++) {
        CHECK(tsuzuri_tz_chan_send(c, &i, 1) == TZR_OK); /* waits for the receiver */
        CHECK(tsuzuri_tz_sleep(100000) == 0);
        CHECK(same_thread(before, this_thread()));
    }
    tsuzuri_tz_callback_exit(depth);
}
static void callback_caller(void *env) {
    tsuzuri_tz_blocking_enter();
    block_ms(5);
    callback_body(env); /* the host calls back */
    block_ms(5);
    tsuzuri_tz_blocking_exit();
    tsuzuri_tz_yield();
}
static void callback_receiver(void *env) {
    int64_t v;
    for (int i = 0; i < 20; i++) {
        CHECK(tsuzuri_tz_chan_recv(env, &v, 1) == TZR_OK);
        atomic_fetch_add(&callback_got, v);
    }
}
static void test_blocking_callback(void) {
    tzr_chan *c = chan_make(8, 0);
    atomic_store(&callback_got, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 4; i++) {
        tsuzuri_tz_go(callback_caller, c);
        tsuzuri_tz_go(callback_receiver, c);
    }
    join(scope);
    CHECK(atomic_load(&callback_got) == 4 * 210);
    /* a thread that is not an M, and a callback outside a call, do nothing */
    CHECK(tsuzuri_tz_callback_enter() == 0);
    tsuzuri_tz_callback_exit(0);
    free(c);
    printf("blocking callback: ok\n");
}

/* Routine.with_locked_thread: the G stays on one thread through yields, waits and sleeps, and
 * others still run (with one P, its waits give the P away). */
static _Atomic int64_t locked_moves;
static void locked_partner(void *env) {
    int64_t v;
    while (tsuzuri_tz_chan_recv(env, &v, 1) == TZR_OK && v >= 0) CHECK(tsuzuri_tz_chan_send(env, &v, 1) == TZR_OK);
}
static void locked_worker(void *env) {
    tzr_chan *c = env;
    tsuzuri_tz_lock_thread();
    thread_id home = this_thread();
    for (int64_t i = 0; i < 200; i++) {
        CHECK(tsuzuri_tz_chan_send(c, &i, 1) == TZR_OK);
        int64_t back = -2;
        CHECK(tsuzuri_tz_chan_recv(c, &back, 1) == TZR_OK && back == i);
        if (i % 10 == 0) CHECK(tsuzuri_tz_sleep(50000) == 0);
        tsuzuri_tz_yield();
        if (!same_thread(home, this_thread())) atomic_fetch_add(&locked_moves, 1);
    }
    tsuzuri_tz_unlock_thread();
    int64_t stop = -1;
    CHECK(tsuzuri_tz_chan_send(c, &stop, 1) == TZR_OK);
}
/* A locked G that yields until a G back from a blocking call sets a flag: with one P its yield gives the
 * P to that G's M, which waits for it, or the two would wait for each other for ever. */
static _Atomic int locked_flag, blocked_inside;
static void locked_yielder(void *env) {
    (void)env;
    tsuzuri_tz_lock_thread();
    double t = seconds();
    while (!atomic_load(&locked_flag)) {
        CHECK(seconds() - t < 60.0);
        tsuzuri_tz_yield();
    }
    tsuzuri_tz_unlock_thread();
}
static void flag_after_call(void *env) {
    (void)env;
    tsuzuri_tz_blocking_enter();
    atomic_store(&blocked_inside, 1);
    block_ms(20);
    tsuzuri_tz_blocking_exit();
    atomic_store(&locked_flag, 1);
}
static void test_locked_yield(void) {
    for (int round = 0; round < 5; round++) {
        atomic_store(&locked_flag, 0);
        atomic_store(&blocked_inside, 0);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(flag_after_call, NULL);
        while (!atomic_load(&blocked_inside)) tzr_os_yield();
        tsuzuri_tz_go(locked_yielder, NULL);
        join(scope);
    }
    printf("locked yield: ok\n");
}

/* Two locked Gs that yield until a queued G sets the flag: with one P too, the queued G runs at the
 * next yield; the two do not hand the P only to each other (which let it run only now and then). */
static _Atomic int locked_yielding, setter_queued;
static _Atomic int64_t yields_after_queued;
static void locked_counting_yielder(void *env) {
    (void)env;
    atomic_fetch_add(&locked_yielding, 1);
    tsuzuri_tz_lock_thread();
    while (!atomic_load(&locked_flag)) {
        if (atomic_load(&setter_queued)) atomic_fetch_add(&yields_after_queued, 1);
        tsuzuri_tz_yield();
    }
    tsuzuri_tz_unlock_thread();
}
static void flag_setter(void *env) {
    (void)env;
    atomic_store(&locked_flag, 1);
}
static void test_locked_yielders(void) {
    for (int round = 0; round < 5; round++) {
        atomic_store(&locked_flag, 0);
        atomic_store(&locked_yielding, 0);
        atomic_store(&setter_queued, 0);
        atomic_store(&yields_after_queued, 0);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(locked_counting_yielder, NULL);
        tsuzuri_tz_go(locked_counting_yielder, NULL);
        while (atomic_load(&locked_yielding) < 2) tzr_os_yield();
        tsuzuri_tz_go(flag_setter, NULL);
        atomic_store(&setter_queued, 1);
        join(scope);
        /* a few yields of each until the M that runs the queue gets the P (thousands before). With
         * more Ps than the two locked Gs hold, an idle P runs the queue whatever they do, and they
         * count how soon the OS wakes its thread, which under TSan can take more than 100 yields */
        if (tzr_sched.nprocs <= 2) CHECK(atomic_load(&yields_after_queued) < 100);
    }
    printf("locked yielders: ok\n");
}

#if defined(TZR_OBJC_POOLS)
/* M10: the pools that the scheduler of an Objective-C image runs around each run of a G. The class
 * is made with the runtime's C functions and counts its objects between its allocation and its
 * dealloc; `pool_autorelease` puts new objects into the pool of the calling thread. */
#include <objc/message.h>
#include <objc/runtime.h>
static _Atomic long pool_live;
static _Atomic int pool_deep_ran;
static Class pool_class;
static Class pool_deep_class;
static void pool_dealloc(id self, SEL command) {
    atomic_fetch_sub(&pool_live, 1);
    struct objc_super super = {self, class_getSuperclass(pool_class)};
    ((void (*)(struct objc_super *, SEL))objc_msgSendSuper)(&super, command);
}
/* A dealloc that needs more stack than the 256 KiB that g0 has in a runtime without the pools. */
static TZR_NOINLINE long pool_deep(volatile char *below, int depth) {
    volatile char frame[4096];
    frame[0] = (char)depth;
    frame[sizeof frame - 1] = below ? below[0] : 0;
    if (depth == 0) return frame[0] + frame[sizeof frame - 1];
    return pool_deep(frame, depth - 1) + frame[0];
}
static void pool_deep_dealloc(id self, SEL command) {
    (void)pool_deep(NULL, 100); /* more than 400 KiB */
    atomic_store(&pool_deep_ran, 1);
    atomic_fetch_sub(&pool_live, 1);
    struct objc_super super = {self, class_getSuperclass(pool_deep_class)};
    ((void (*)(struct objc_super *, SEL))objc_msgSendSuper)(&super, command);
}
static Class pool_make_class(const char *name, IMP dealloc) {
    Class made = objc_allocateClassPair(objc_getClass("NSObject"), name, 0);
    CHECK(made != Nil);
    CHECK(class_addMethod(made, sel_registerName("dealloc"), dealloc, "v@:"));
    objc_registerClassPair(made);
    return made;
}
static void pool_autorelease(Class of, long count) {
    for (long i = 0; i < count; i++) {
        id object = ((id (*)(id, SEL))objc_msgSend)((id)of, sel_registerName("new"));
        atomic_fetch_add(&pool_live, 1);
        ((id (*)(id, SEL))objc_msgSend)(object, sel_registerName("autorelease"));
    }
}
static void pool_wait_for_zero(void) {
    double t = seconds();
    while (atomic_load(&pool_live) != 0) {
        CHECK(seconds() - t < 60.0);
        tzr_os_yield();
    }
}
/* What a G autoreleased is released when it gives its thread back: before it goes on after a yield,
 * right after it began to wait (whoever wakes it may be faster than the pop), and before the
 * boundary that waits for it learns that it ended. */
static void pool_yielder(void *env) {
    (void)env;
    pool_autorelease(pool_class, 100);
    CHECK(atomic_load(&pool_live) == 100);
    tsuzuri_tz_yield();
    CHECK(atomic_load(&pool_live) == 0);
    pool_autorelease(pool_class, 50);
    CHECK(tsuzuri_tz_sleep(1000000) == 0);
    pool_wait_for_zero();
    pool_autorelease(pool_class, 7); /* the end of the G pops these */
}
/* A locked G keeps its thread, and with it the pool of its run and a pool of its own above it. */
static void pool_locked(void *env) {
    (void)env;
    tsuzuri_tz_lock_thread();
    void *own = objc_autoreleasePoolPush();
    pool_autorelease(pool_class, 5);
    tsuzuri_tz_yield();
    CHECK(tsuzuri_tz_sleep(1000000) == 0);
    CHECK(atomic_load(&pool_live) == 5);
    objc_autoreleasePoolPop(own);
    CHECK(atomic_load(&pool_live) == 0);
    pool_autorelease(pool_class, 6);
    tsuzuri_tz_yield();
    CHECK(atomic_load(&pool_live) == 6);
    tsuzuri_tz_unlock_thread();
    tsuzuri_tz_yield();
    CHECK(atomic_load(&pool_live) == 0);
}
static void pool_deep_owner(void *env) {
    (void)env;
    pool_autorelease(pool_deep_class, 1);
}
static void test_objc_pools(void) {
    if (pool_class == Nil) {
        pool_class = pool_make_class("TzrPoolProbe", (IMP)pool_dealloc);
        pool_deep_class = pool_make_class("TzrPoolDeepProbe", (IMP)pool_deep_dealloc);
    }
    for (int round = 0; round < 20; round++) {
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(pool_yielder, NULL);
        join(scope);
        CHECK(atomic_load(&pool_live) == 0); /* popped before the boundary was told */
        scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(pool_locked, NULL);
        join(scope);
        CHECK(atomic_load(&pool_live) == 0);
    }
    atomic_store(&pool_deep_ran, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(pool_deep_owner, NULL);
    join(scope);
    CHECK(atomic_load(&pool_deep_ran) && atomic_load(&pool_live) == 0);
    printf("objc pools: ok\n");
}
#endif

static void test_locked_thread(void) {
    atomic_store(&locked_moves, 0);
    tzr_chan *c[3];
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 3; i++) {
        c[i] = chan_make(8, 0);
        tsuzuri_tz_go(locked_worker, c[i]);
        tsuzuri_tz_go(locked_partner, c[i]);
    }
    join(scope);
    CHECK(atomic_load(&locked_moves) == 0);
    CHECK(tzr_sched.nmlocked == 0);
    for (int i = 0; i < 3; i++) free(c[i]);
    tsuzuri_tz_lock_thread(); /* a thread that is not an M: nothing */
    tsuzuri_tz_unlock_thread();
    printf("locked thread: ok\n");
}

/* W28: on Windows, `tsuzuri_tz_lock_thread` ensures a >= 64 KiB stack guarantee on fibers whose
 * reservation is at least 256 KiB, while unlocked fibers keep the guarantee that every fiber starts
 * with (TZ16: `tzr_fiber_guarantee`, zero unless the machine's exception CONTEXT is larger than a
 * page) and small-stack fibers (`TSUZURI_TZROUTINE_STACK_KIB=64`) are left alone. */
static _Atomic int guarantee_arrived;
static _Atomic int guarantee_release;
static _Atomic int guarantee_unlocked_zero;
static _Atomic int guarantee_locked_ok;

static void locked_guarantee_worker(void *arg) {
    int mode = (int)(intptr_t)arg; /* 0 = unlocked, 1 = fresh lock_thread, 2 = already anchor-pinned */
    atomic_fetch_add(&guarantee_arrived, 1);
    while (!atomic_load(&guarantee_release)) tsuzuri_tz_yield();
#if defined(_WIN32)
    ULONG before = 0;
    CHECK(SetThreadStackGuarantee(&before));
    if (mode == 0) {
        if (before == tzr_fiber_guarantee) atomic_fetch_add(&guarantee_unlocked_zero, 1);
        return;
    }
    uint64_t anchor = mode == 2 ? tzr_anchor_pin_current() : 0;
    if (mode == 2) CHECK(tzr_this_m()->curg->locks > 0);
    tsuzuri_tz_lock_thread();
    ULONG after = 0;
    CHECK(SetThreadStackGuarantee(&after));
    if (tzr_sched.stack_size >= 256 * 1024) {
        CHECK(after >= 64 * 1024);
    } else {
        CHECK(after == before);
    }
    atomic_fetch_add(&guarantee_locked_ok, 1);
    tsuzuri_tz_unlock_thread();
    if (anchor != 0) tzr_anchor_unpin_current(anchor);
#else
    if (mode != 0) {
        uint64_t anchor = mode == 2 ? tzr_anchor_pin_current() : 0;
        tsuzuri_tz_lock_thread();
        atomic_fetch_add(&guarantee_locked_ok, 1);
        tsuzuri_tz_unlock_thread();
        if (anchor != 0) tzr_anchor_unpin_current(anchor);
    } else {
        atomic_fetch_add(&guarantee_unlocked_zero, 1);
    }
#endif
}

#if defined(_WIN32)
static void locked_64_worker(void *arg) {
    (void)arg;
    CHECK(tzr_sched.stack_size < 256 * 1024);
    tsuzuri_tz_lock_thread();
    ULONG guarantee = 0;
    CHECK(SetThreadStackGuarantee(&guarantee) && guarantee == tzr_fiber_guarantee);
    tsuzuri_tz_unlock_thread();
}
static void locked_64_body(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(locked_64_worker, NULL);
    join(scope);
}
#endif

static void test_locked_guarantee(void) {
    atomic_store(&guarantee_arrived, 0);
    atomic_store(&guarantee_release, 0);
    atomic_store(&guarantee_unlocked_zero, 0);
    atomic_store(&guarantee_locked_ok, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 8; i++) {
        int mode = i < 2 ? 1 : (i < 4 ? 2 : 0);
        tsuzuri_tz_go(locked_guarantee_worker, (void *)(intptr_t)mode);
    }
    while (atomic_load(&guarantee_arrived) < 8) tzr_os_yield();
    atomic_store(&guarantee_release, 1);
    join(scope);
    CHECK(atomic_load(&guarantee_locked_ok) == 4);
    CHECK(atomic_load(&guarantee_unlocked_zero) >= 1);
#if defined(_WIN32)
    int small = run_child_with("child-locked-64", "64");
    CHECK_EXITED(small, 0);
#endif
    printf("locked guarantee: ok\n");
}

/* W29: an urgent callback whose P was retaken by sysmon joins the front of `pwait` ahead of
 * ordinary blocking-exit waiters, nudges sysmon, and causes `tzr_preempt_scan` to request
 * preemption on a running P younger than `TZR_PREEMPT_AFTER` (verified deterministically without
 * wall-clock thresholds). */
static _Atomic int cb_urgent_ord_in_syscall;
static _Atomic int cb_urgent_cb_in_syscall;
static _Atomic int cb_urgent_ord_retaken;
static _Atomic int cb_urgent_cb_retaken;
static _Atomic int cb_urgent_ord_exit_go;
static _Atomic int cb_urgent_cb_enter_go;
static _Atomic int cb_urgent_spinners_running;
static _Atomic int cb_urgent_allow_yield;
static _Atomic int cb_urgent_yield_token;
static _Atomic int cb_urgent_done;
static _Atomic int cb_urgent_seq;
static _Atomic int cb_urgent_cb_order;
static _Atomic int cb_urgent_ord_order;
static _Atomic(tzr_m *) cb_urgent_cb_m;

static void cb_urgent_gated_spinner(void *arg) {
    (void)arg;
    atomic_fetch_add_explicit(&cb_urgent_spinners_running, 1, memory_order_release);
    while (!atomic_load_explicit(&cb_urgent_allow_yield, memory_order_acquire)) {
        tzr_os_yield();
    }
    uint64_t x = 1;
    while (!atomic_load_explicit(&cb_urgent_done, memory_order_acquire)) {
        x = x * 6364136223846793005ULL + 1;
        /* Until `cb_urgent_done` is set by `cb_urgent_caller`, let at most ONE preempted spinner
         * hand off its P so only the head of `pwait` can wake and run first. */
        if (atomic_load_explicit(&tzr_this_m()->p->preempt, memory_order_relaxed) != 0) {
            int expected = 1;
            if (atomic_load_explicit(&cb_urgent_done, memory_order_acquire)
                || atomic_compare_exchange_strong_explicit(&cb_urgent_yield_token, &expected, 0,
                                                           memory_order_acq_rel, memory_order_relaxed)) {
                tsuzuri_tz_preempt_check(&tsuzuri_tz_preempt_pending);
                continue;
            }
        }
        if (atomic_load_explicit(&cb_urgent_yield_token, memory_order_acquire) == 0) {
            tzr_os_yield();
        }
    }
    (void)x;
}

static void cb_urgent_ordinary_waiter(void *arg) {
    (void)arg;
    tsuzuri_tz_lock_thread();
    tzr_p *orig_p = tzr_this_m()->p;
    tsuzuri_tz_blocking_enter();
    atomic_store_explicit(&cb_urgent_ord_in_syscall, 1, memory_order_release);
    while (atomic_load_explicit(&orig_p->status, memory_order_acquire) == TZR_P_SYSCALL) {
        tzr_os_yield();
    }
    atomic_store_explicit(&cb_urgent_ord_retaken, 1, memory_order_release);
    while (!atomic_load_explicit(&cb_urgent_ord_exit_go, memory_order_acquire)) {
        tzr_os_yield();
    }
    /* Enters `tzr_pwait_push` first while all Ps are held by gated spinners. */
    tsuzuri_tz_blocking_exit();
    int order = atomic_fetch_add_explicit(&cb_urgent_seq, 1, memory_order_acq_rel) + 1;
    atomic_store_explicit(&cb_urgent_ord_order, order, memory_order_release);
    tsuzuri_tz_unlock_thread();
}

static void cb_urgent_caller(void *arg) {
    (void)arg;
    tsuzuri_tz_lock_thread();
    tzr_m *m = tzr_this_m();
    CHECK(m != NULL && m->p != NULL);
    atomic_store_explicit(&cb_urgent_cb_m, m, memory_order_release);
    tzr_p *orig_p = m->p;
    tsuzuri_tz_blocking_enter();
    atomic_store_explicit(&cb_urgent_cb_in_syscall, 1, memory_order_release);
    while (atomic_load_explicit(&orig_p->status, memory_order_acquire) == TZR_P_SYSCALL) {
        tzr_os_yield();
    }
    atomic_store_explicit(&cb_urgent_cb_retaken, 1, memory_order_release);
    while (!atomic_load_explicit(&cb_urgent_cb_enter_go, memory_order_acquire)) {
        tzr_os_yield();
    }
    errno = 37;
#if defined(_WIN32)
    SetLastError(0x1357u);
#endif
    /* Real callback entry: must push ahead of `cb_urgent_ordinary_waiter` and nudge sysmon. */
    int32_t depth = tsuzuri_tz_callback_enter();
    CHECK(depth == 1);
    CHECK(errno == 37);
#if defined(_WIN32)
    CHECK(GetLastError() == 0x1357u);
#endif
    void *cb_scope = tsuzuri_tz_callback_scope_enter();
    CHECK(atomic_load_explicit(&cb_urgent_ord_order, memory_order_acquire) == 0);
    int order = atomic_fetch_add_explicit(&cb_urgent_seq, 1, memory_order_acq_rel) + 1;
    atomic_store_explicit(&cb_urgent_cb_order, order, memory_order_release);
    atomic_store_explicit(&cb_urgent_done, 1, memory_order_release);
    tsuzuri_tz_callback_scope_leave(cb_scope);
    tsuzuri_tz_callback_exit(depth);
    tsuzuri_tz_blocking_exit();
    tsuzuri_tz_unlock_thread();
}

static void callback_release_pin_body(void *env) {
    (void)env;
    tzr_m *start = tzr_this_m();
    CHECK(start != NULL && start->curg != NULL && start->syscall_depth == 0);
    int32_t outer = tsuzuri_tz_callback_enter();
    int32_t inner = tsuzuri_tz_callback_enter();
    CHECK(outer == -1 && inner == -1);
    CHECK(start->curg->locks == 2 && start->curg->lockedm == start && start->syscall_depth == 0);
    tsuzuri_tz_callback_exit(inner);
    CHECK(start->curg->locks == 1 && start->curg->lockedm == start && start->syscall_depth == 0);
    tsuzuri_tz_yield();
    CHECK(tzr_this_m() == start);
    CHECK(tsuzuri_tz_sleep(1000000) == 0);
    CHECK(tzr_this_m() == start);
    tsuzuri_tz_callback_exit(outer);
    CHECK(start->curg->locks == 0 && start->curg->lockedm == NULL && start->syscall_depth == 0);
}

static void test_callback_release_pin(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(callback_release_pin_body, NULL);
    join(scope);
    printf("callback release pin: ok\n");
}

static void test_callback_urgent(void) {
    /* 1. Direct `tzr_preempt_scan` check on a young running P (`now - seen_at == 0 < TZR_PREEMPT_AFTER`)
     * while sysmon is parked: acquire `tzr_sched.lock` before `tzr_sysmon_state.lock` to match the
     * runtime lock order (`tzr_startm -> tzr_pidleget -> tzr_sysmon_kick`). */
    {
        void *warm = tsuzuri_tz_scope_enter();
        tsuzuri_tz_scope_leave(warm);
        tzr_sysmon_start();
        for (;;) {
            while (!atomic_load_explicit(&tzr_sysmon_state.parked, memory_order_acquire)) tzr_os_yield();
            tzr_mutex_lock(&tzr_sched.lock);
            tzr_mutex_lock(&tzr_sysmon_state.lock);
            if (atomic_load_explicit(&tzr_sysmon_state.parked, memory_order_acquire)
                && atomic_load_explicit(&tzr_sched.npidle, memory_order_acquire) == tzr_sched.nprocs)
                break;
            tzr_mutex_unlock(&tzr_sysmon_state.lock);
            tzr_mutex_unlock(&tzr_sched.lock);
        }
        tzr_p *p0 = tzr_sched.allp[0];
        tzr_m fake_runm = {0}, reg_waiter = {0}, urg_waiter = {0};
        int saved_npidle = atomic_load(&tzr_sched.npidle);
        int saved_status = atomic_load(&p0->status);
        tzr_m *saved_runm = atomic_load(&p0->runm);
        uint32_t tick = atomic_load(&p0->schedtick);
        int64_t now = tzr_nanotime();
        atomic_store(&tzr_sched.npidle, 0);
        atomic_store(&p0->status, TZR_P_RUNNING);
        atomic_store(&p0->runm, &fake_runm);
        tzr_preempt_clear(p0);
        p0->seen_tick = tick;
        p0->seen_at = now;

        tzr_pwait_push(&reg_waiter);
        CHECK(tzr_preempt_scan(now) == 0);
        CHECK(atomic_load(&p0->preempt) == 0);
        CHECK(tzr_pwait_pop() == &reg_waiter);

        tzr_pwait_push_urgent(&urg_waiter);
        CHECK(tzr_preempt_scan(now) == 1);
        CHECK(atomic_load(&p0->preempt) == 1);
        tzr_preempt_clear(p0);
        CHECK(tzr_pwait_pop() == &urg_waiter);

        /* Queue invariant: urgent pushes stay FIFO among themselves and ahead of ordinary waiters. */
        tzr_m reg2 = {0}, urg2 = {0};
        tzr_pwait_push(&reg_waiter);
        tzr_pwait_push(&reg2);
        tzr_pwait_push_urgent(&urg_waiter);
        tzr_pwait_push_urgent(&urg2);
        CHECK(atomic_load(&tzr_sched.npwait) == 4 && atomic_load(&tzr_sched.npwait_urgent) == 2);
        CHECK(tzr_pwait_pop() == &urg_waiter && tzr_pwait_pop() == &urg2);
        CHECK(atomic_load(&tzr_sched.npwait_urgent) == 0 && atomic_load(&tzr_sched.npwait) == 2);
        CHECK(tzr_pwait_pop() == &reg_waiter && tzr_pwait_pop() == &reg2 && tzr_pwait_pop() == NULL);

        atomic_store(&p0->runm, saved_runm);
        atomic_store(&p0->status, saved_status);
        atomic_store(&tzr_sched.npidle, saved_npidle);
        tzr_mutex_unlock(&tzr_sysmon_state.lock);
        tzr_mutex_unlock(&tzr_sched.lock);
    }

    /* 2. End-to-end check through real `tsuzuri_tz_blocking_exit()` + real `tsuzuri_tz_callback_enter()`:
     * - `ordinary_waiter` enters `pwait` FIRST (`npwait == 1`, `npwait_urgent == 0`, `parked` stays 1).
     * - `cb_urgent_caller` calls `tsuzuri_tz_callback_enter()`: while spinners remain gated,
     *   `npwait == 2`, `npwait_urgent == 1`, `pwait` head is `cb_urgent_cb_m`, `tzr_sysmon_nudge()`
     *   clears `tzr_sysmon_state.parked` while `npidle == 0`, and sysmon sets `preempt_pending > 0`.
     * - Releasing one spinner token hands that single P to `cb_urgent_caller` ahead of `ordinary_waiter`
     *   (`cb_ord == 1 && ord_ord == 2`). */
    for (int round = 0; round < 8; ++round) {
        atomic_store(&cb_urgent_ord_in_syscall, 0);
        atomic_store(&cb_urgent_cb_in_syscall, 0);
        atomic_store(&cb_urgent_ord_retaken, 0);
        atomic_store(&cb_urgent_cb_retaken, 0);
        atomic_store(&cb_urgent_ord_exit_go, 0);
        atomic_store(&cb_urgent_cb_enter_go, 0);
        atomic_store(&cb_urgent_spinners_running, 0);
        atomic_store(&cb_urgent_allow_yield, 0);
        atomic_store(&cb_urgent_yield_token, 1);
        atomic_store(&cb_urgent_done, 0);
        atomic_store(&cb_urgent_seq, 0);
        atomic_store(&cb_urgent_cb_order, 0);
        atomic_store(&cb_urgent_ord_order, 0);
        atomic_store(&cb_urgent_cb_m, NULL);

        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(cb_urgent_ordinary_waiter, NULL);
        while (!atomic_load_explicit(&cb_urgent_ord_in_syscall, memory_order_acquire)) tzr_os_yield();

        tsuzuri_tz_go(cb_urgent_caller, NULL);
        while (!atomic_load_explicit(&cb_urgent_cb_in_syscall, memory_order_acquire)) tzr_os_yield();

        /* Wait until sysmon retakes both syscall Ps back to `pidle`, then spawn one gated spinner at
         * a time so `tzr_globrunqget` never batches two gated spinners onto one P's local runq. */
        while (!atomic_load_explicit(&cb_urgent_ord_retaken, memory_order_acquire)
               || !atomic_load_explicit(&cb_urgent_cb_retaken, memory_order_acquire)
               || atomic_load_explicit(&tzr_sched.npidle, memory_order_acquire) != tzr_sched.nprocs) {
            tzr_os_yield();
        }
        for (int i = 0; i < tzr_sched.nprocs; ++i) {
            tsuzuri_tz_go(cb_urgent_gated_spinner, NULL);
            while (atomic_load_explicit(&cb_urgent_spinners_running, memory_order_acquire) < i + 1) {
                tzr_os_yield();
            }
        }
        CHECK(atomic_load_explicit(&tzr_sched.npidle, memory_order_acquire) == 0);

        /* Flush sysmon past its idle-wakeup block (`parked = 0`) into its `npidle == 0` periodic loop;
         * from here while `npidle == 0`, only `tzr_sysmon_nudge()` touches `parked`. */
        tzr_sysmon_nudge();
        for (;;) {
            tzr_mutex_lock(&tzr_sysmon_state.lock);
            int settled = !tzr_sysmon_state.nudged;
            tzr_mutex_unlock(&tzr_sysmon_state.lock);
            if (settled) break;
            tzr_os_yield();
        }
        atomic_store_explicit(&tzr_sysmon_state.parked, 1, memory_order_release);

        /* Queue the ordinary blocking-exit waiter first while all Ps remain occupied. */
        atomic_store_explicit(&cb_urgent_ord_exit_go, 1, memory_order_release);
        while (atomic_load_explicit(&tzr_sched.npwait, memory_order_acquire) < 1) {
            tzr_os_yield();
        }
        CHECK(atomic_load(&tzr_sched.npwait_urgent) == 0);
        CHECK(atomic_load_explicit(&tzr_sysmon_state.parked, memory_order_acquire) == 1);

        for (int i = 0; i < tzr_sched.nprocs; ++i) {
            tzr_preempt_clear(tzr_sched.allp[i]);
        }

        /* Now let `cb_urgent_caller` invoke `tsuzuri_tz_callback_enter()`. */
        atomic_store_explicit(&cb_urgent_cb_enter_go, 1, memory_order_release);
        while (atomic_load_explicit(&tzr_sched.npwait, memory_order_acquire) < 2
               || atomic_load_explicit(&tzr_sysmon_state.parked, memory_order_acquire) != 0
               || atomic_load_explicit(&tsuzuri_tz_preempt_pending, memory_order_acquire) == 0) {
            tzr_os_yield();
        }
        tzr_mutex_lock(&tzr_sched.lock);
        CHECK(atomic_load(&tzr_sched.npwait_urgent) == 1);
        CHECK(tzr_sched.pwait == atomic_load(&cb_urgent_cb_m));
        tzr_mutex_unlock(&tzr_sched.lock);

        atomic_store_explicit(&cb_urgent_allow_yield, 1, memory_order_release);
        join(scope);

        int cb_ord = atomic_load(&cb_urgent_cb_order);
        int ord_ord = atomic_load(&cb_urgent_ord_order);
        CHECK(cb_ord == 1 && ord_ord == 2);
        CHECK(atomic_load(&tzr_sched.nmsys) == 0);
        CHECK(atomic_load(&tzr_sched.npwait) == 0);
        CHECK(atomic_load(&tzr_sched.npwait_urgent) == 0);
    }

    printf("callback urgent: ok\n");
}

/* 31. the netpoller (TZ08 Phases 2 and 3): a G that waits for a socket waits alone, wakes when its
 * socket is ready, at its deadline, or when the socket is closed. A pair of connected sockets: a Unix
 * socket pair, or two loopback TCP sockets on Windows. */
#if defined(_WIN32)
typedef SOCKET sock;
static void nonblocking_pair(sock fds[2]) {
    static int started;
    if (!started) {
        WSADATA data;
        CHECK(WSAStartup(MAKEWORD(2, 2), &data) == 0);
        started = 1;
    }
    sock listener = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in address;
    int length = sizeof address;
    memset(&address, 0, sizeof address);
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    CHECK(listener != INVALID_SOCKET && bind(listener, (struct sockaddr *)&address, sizeof address) == 0);
    CHECK(getsockname(listener, (struct sockaddr *)&address, &length) == 0 && listen(listener, 1) == 0);
    fds[1] = socket(AF_INET, SOCK_STREAM, 0);
    CHECK(connect(fds[1], (struct sockaddr *)&address, sizeof address) == 0);
    fds[0] = accept(listener, NULL, NULL);
    CHECK(fds[0] != INVALID_SOCKET);
    closesocket(listener);
    for (int i = 0; i < 2; i++) {
        u_long enable = 1;
        CHECK(ioctlsocket(fds[i], FIONBIO, &enable) == 0);
    }
}
static int sock_read(sock fd, char *byte) { return recv(fd, byte, 1, 0); }
static int sock_write(sock fd, const char *byte) { return send(fd, byte, 1, 0); }
static int sock_would_block(void) { return WSAGetLastError() == WSAEWOULDBLOCK; }
static void sock_close(sock fd) { closesocket(fd); }
#else
typedef int sock;
static void nonblocking_pair(sock fds[2]) {
    CHECK(socketpair(AF_UNIX, SOCK_STREAM, 0, fds) == 0);
    for (int i = 0; i < 2; i++) CHECK(fcntl(fds[i], F_SETFL, fcntl(fds[i], F_GETFL) | O_NONBLOCK) == 0);
}
static int sock_read(sock fd, char *byte) { return (int)read(fd, byte, 1); }
static int sock_write(sock fd, const char *byte) { return (int)write(fd, byte, 1); }
static int sock_would_block(void) { return errno == EAGAIN || errno == EWOULDBLOCK; }
static void sock_close(sock fd) { close(fd); }
#endif
/* Reads one byte as net.c does: try, and wait in the netpoller while there is none. */
static int read_byte(sock fd, int64_t timeout, char *byte) {
    for (;;) {
        int n = sock_read(fd, byte);
        if (n == 1) return 0;
        if (n == 0) return 2;
        CHECK(sock_would_block());
        int32_t waited = tzr_netpoll_wait((intptr_t)fd, 0, timeout, NULL, 0);
        CHECK(waited == 0 || waited == 1);
        if (waited == 1) return 1;
    }
}
/* After the waits: no G waits in the netpoller, and no timer is pending. A NET timer that fired is
 * counted out by the timer thread after it lets its lock go, and the G that it woke may have left
 * before that, so the count may still fall for a moment. */
static void netpoll_settled(void) {
    CHECK(atomic_load(&tzr_sched.nnetwait) == 0);
    double t = seconds();
    while (atomic_load(&tzr_sched.ntimers) != 0) {
        CHECK(seconds() - t < 10.0);
        tzr_os_yield();
    }
}
static sock netpoll_fds[100][2];
static _Atomic int64_t netpoll_turn;
static int64_t netpoll_woke[100];
static void netpoll_reader(void *env) {
    int i = (int)(intptr_t)env;
    char byte;
    CHECK(read_byte(netpoll_fds[i][0], -1, &byte) == 0 && byte == (char)i);
    netpoll_woke[i] = atomic_fetch_add(&netpoll_turn, 1);
}
static void netpoll_writer(void *env) {
    (void)env;
    for (int i = 99; i >= 0; i--) {
        char byte = (char)i;
        int64_t before = atomic_load(&netpoll_turn);
        CHECK(sock_write(netpoll_fds[i][1], &byte) == 1);
        while (atomic_load(&netpoll_turn) == before) tsuzuri_tz_yield();
    }
}
static void test_netpoll_pipe(void) {
    for (int i = 0; i < 100; i++) nonblocking_pair(netpoll_fds[i]);
    atomic_store(&netpoll_turn, 0);
    tzr_mutex_lock(&tzr_sched.lock);
    int ms = tzr_sched.mcount; /* the cases before may have left idle Ms */
    tzr_mutex_unlock(&tzr_sched.lock);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 100; i++) tsuzuri_tz_go(netpoll_reader, (void *)(intptr_t)i);
    /* every reader waits in the netpoller before the writer starts */
    while (atomic_load(&tzr_sched.nnetwait) < 100) tzr_os_yield();
    /* they wait without their Ms: a blocking wait would hold one M each */
    tzr_mutex_lock(&tzr_sched.lock);
    ms = tzr_sched.mcount - ms;
    tzr_mutex_unlock(&tzr_sched.lock);
    CHECK(ms <= tzr_sched.nprocs + 4);
    tsuzuri_tz_go(netpoll_writer, NULL);
    join(scope);
    /* each reader woke when its descriptor had a byte: in the order of the writes */
    for (int i = 0; i < 100; i++) CHECK(netpoll_woke[i] == 99 - i);
    for (int i = 0; i < 100; i++) {
        sock_close(netpoll_fds[i][0]);
        sock_close(netpoll_fds[i][1]);
    }
    CHECK(atomic_load(&tzr_sched.nnetwait) == 0);
    printf("netpoll pipe: ok\n");
}

static _Atomic int64_t netpoll_ticks;
static _Atomic int netpoll_stop;
static void netpoll_ticker(void *env) {
    (void)env;
    while (!atomic_load(&netpoll_stop)) {
        atomic_fetch_add(&netpoll_ticks, 1);
        CHECK(tsuzuri_tz_sleep(1000000) == 0);
    }
}
static void netpoll_timeout_reader(void *env) {
    sock *fds = env;
    char byte;
    double t = seconds();
    int64_t ticks = atomic_load(&netpoll_ticks);
    CHECK(read_byte(fds[0], 30000000, &byte) == 1); /* nobody writes: the deadline */
    CHECK(seconds() - t >= 0.029);
    CHECK(atomic_load(&netpoll_ticks) > ticks); /* the other tzroutine ran meanwhile */
    /* ready before its deadline: the timer goes */
    CHECK(sock_write(fds[1], "x") == 1);
    CHECK(read_byte(fds[0], 5000000000, &byte) == 0 && byte == 'x');
    atomic_store(&netpoll_stop, 1);
}
static void test_netpoll_timeout(void) {
    sock fds[2];
    nonblocking_pair(fds);
    atomic_store(&netpoll_stop, 0);
    atomic_store(&netpoll_ticks, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(netpoll_ticker, NULL);
    tsuzuri_tz_go(netpoll_timeout_reader, fds);
    join(scope);
    sock_close(fds[0]);
    sock_close(fds[1]);
    netpoll_settled();
    printf("netpoll timeout: ok\n");
}

/* net.c's table of open handles, for one handle (7): open while `netpoll_open_handle` says so. */
static _Atomic int netpoll_open_handle;
static int32_t netpoll_open(int64_t handle, intptr_t descriptor) {
    (void)descriptor;
    return handle == 7 && atomic_load(&netpoll_open_handle);
}
static void netpoll_close_reader(void *env) {
    sock fd = *(sock *)env;
    /* the close of its socket wakes it as ready */
    CHECK(tzr_netpoll_wait((intptr_t)fd, 0, -1, netpoll_open, 7) == 0);
}
static void netpoll_closed_reader(void *env) {
    sock fd = *(sock *)env;
    /* a reader that got EAGAIN before its handle was closed and its descriptor taken by another
     * socket: the wait does not start on the other socket, it is ready (net.c reports the close) */
    CHECK(tzr_netpoll_wait((intptr_t)fd, 0, -1, netpoll_open, 7) == 0 && atomic_load(&tzr_sched.nnetwait) == 0);
}
static void netpoll_reused_reader(void *env) {
    sock fd = *(sock *)env;
    char byte;
    for (;;) {
        int n = sock_read(fd, &byte);
        if (n == 1) break;
        CHECK(n < 0 && sock_would_block());
        CHECK(tzr_netpoll_wait((intptr_t)fd, 0, -1, netpoll_open, 7) == 0);
    }
    CHECK(byte == 'r');
}
static void test_netpoll_close(void) {
    for (int round = 0; round < 20; round++) {
        sock fds[2];
        nonblocking_pair(fds);
        atomic_store(&netpoll_open_handle, 1);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(netpoll_close_reader, &fds[0]);
        while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
        /* net.c's close: it forgets the handle, calls the hook, then closes the descriptor */
        atomic_store(&netpoll_open_handle, 0);
        tzr_netpoll_close((intptr_t)fds[0]);
        join(scope);
        sock_close(fds[0]);
        sock_close(fds[1]);
        sock again[2];
        nonblocking_pair(again); /* usually takes the same descriptors */
        scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(netpoll_closed_reader, &again[0]);
        join(scope);
        /* the socket that took the descriptor waits as any other: nothing of the close is left */
        atomic_store(&netpoll_open_handle, 1);
        scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(netpoll_reused_reader, &again[0]);
        while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
        CHECK(sock_write(again[1], "r") == 1);
        join(scope);
        tzr_netpoll_close((intptr_t)again[0]);
        sock_close(again[0]);
        sock_close(again[1]);
    }
    printf("netpoll close: ok\n");
}

/* Readiness and deadlines that fall together: each wait is settled once, by whichever comes first. */
typedef struct { sock fds[2]; int64_t timeout; } netpoll_racer;
static _Atomic int64_t netpoll_outcomes[3];
static void netpoll_race_reader(void *env) {
    netpoll_racer *r = env;
    char byte;
    int outcome = read_byte(r->fds[0], r->timeout, &byte);
    atomic_fetch_add(&netpoll_outcomes[outcome], 1);
    if (outcome == 1) CHECK(read_byte(r->fds[0], -1, &byte) == 0); /* the byte comes anyway */
}
static void netpoll_race_writer(void *env) {
    netpoll_racer *r = env;
    for (int spin = (int)(r->timeout / 1000); spin > 0; spin--) tsuzuri_tz_yield();
    CHECK(sock_write(r->fds[1], "y") == 1);
}
static void test_netpoll_race(void) {
    enum { N = 64 };
    netpoll_racer racers[N];
    for (int i = 0; i < 3; i++) atomic_store(&netpoll_outcomes[i], 0);
    for (int round = 0; round < 20; round++) {
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < N; i++) {
            nonblocking_pair(racers[i].fds);
            racers[i].timeout = (int64_t)(i % 8) * 25000;
            tsuzuri_tz_go(netpoll_race_reader, &racers[i]);
            tsuzuri_tz_go(netpoll_race_writer, &racers[i]);
        }
        join(scope);
        for (int i = 0; i < N; i++) {
            sock_close(racers[i].fds[0]);
            sock_close(racers[i].fds[1]);
        }
    }
    CHECK(atomic_load(&netpoll_outcomes[0]) + atomic_load(&netpoll_outcomes[1]) == 20 * N);
    netpoll_settled();
    printf("netpoll race: %lld ready, %lld timed out\n", (long long)atomic_load(&netpoll_outcomes[0]),
           (long long)atomic_load(&netpoll_outcomes[1]));
}

/* PR26: permanent edge-triggered netpoller (zero re-registration syscalls on Keep-Alive steady
 * state), pipelined reads, half-close (EOF), concurrent close + FD reuse, and per-P 4-ary timers. */
static _Atomic int pr26_handle_open;
static int32_t pr26_open_cb(int64_t handle, intptr_t descriptor) {
    (void)descriptor;
    return handle >= 100 && atomic_load_explicit(&pr26_handle_open, memory_order_acquire);
}
static int pr26_read_byte_handle(sock fd, int64_t timeout, int64_t handle, char *byte) {
    for (;;) {
        int n = sock_read(fd, byte);
        if (n == 1) return 0;
        if (n == 0) return 2;
        CHECK(sock_would_block());
        int32_t waited = tzr_netpoll_wait((intptr_t)fd, 0, timeout, pr26_open_cb, handle);
        CHECK(waited == 0 || waited == 1);
        if (waited == 1) return 1;
        if (!pr26_open_cb(handle, (intptr_t)fd)) return 3;
    }
}
typedef struct {
    sock fds[2];
    int64_t handle;
    int rounds;
} pr26_keepalive_ctx;
static void pr26_keepalive_reader(void *env) {
    pr26_keepalive_ctx *ctx = env;
    for (int i = 0; i < ctx->rounds; i++) {
        char b = 0;
        CHECK(pr26_read_byte_handle(ctx->fds[0], 5000000000LL, ctx->handle, &b) == 0);
        CHECK(b == (char)(i & 0x7f));
        CHECK(sock_write(ctx->fds[0], &b) == 1);
    }
    /* Pipelined 2-byte burst followed by a 3rd byte after EAGAIN: never hangs under ET. */
    char p1 = 0, p2 = 0, p3 = 0;
    CHECK(pr26_read_byte_handle(ctx->fds[0], 5000000000LL, ctx->handle, &p1) == 0 && p1 == 'A');
    CHECK(pr26_read_byte_handle(ctx->fds[0], 5000000000LL, ctx->handle, &p2) == 0 && p2 == 'B');
    CHECK(sock_write(ctx->fds[0], "P") == 1);
    CHECK(pr26_read_byte_handle(ctx->fds[0], 5000000000LL, ctx->handle, &p3) == 0 && p3 == 'C');
    CHECK(sock_write(ctx->fds[0], "Q") == 1);
    /* Half-close (shutdown write): parked reader observes EOF (return 2). */
    char eof = 0;
    CHECK(pr26_read_byte_handle(ctx->fds[0], 5000000000LL, ctx->handle, &eof) == 2);
}
static void pr26_keepalive_writer(void *env) {
    pr26_keepalive_ctx *ctx = env;
    for (int i = 0; i < ctx->rounds; i++) {
        /* Let the reader hit EAGAIN and park on every round. */
        while (atomic_load(&tzr_sched.nnetwait) == 0) tsuzuri_tz_yield();
        char out = (char)(i & 0x7f);
        char echo = 0;
        CHECK(sock_write(ctx->fds[1], &out) == 1);
        CHECK(read_byte(ctx->fds[1], 5000000000LL, &echo) == 0 && echo == out);
    }
    while (atomic_load(&tzr_sched.nnetwait) == 0) tsuzuri_tz_yield();
    CHECK(sock_write(ctx->fds[1], "A") == 1);
    CHECK(sock_write(ctx->fds[1], "B") == 1);
    char ack = 0;
    CHECK(read_byte(ctx->fds[1], 5000000000LL, &ack) == 0 && ack == 'P');
    while (atomic_load(&tzr_sched.nnetwait) == 0) tsuzuri_tz_yield();
    CHECK(sock_write(ctx->fds[1], "C") == 1);
    CHECK(read_byte(ctx->fds[1], 5000000000LL, &ack) == 0 && ack == 'Q');
    while (atomic_load(&tzr_sched.nnetwait) == 0) tsuzuri_tz_yield();
#if defined(_WIN32)
    CHECK(shutdown(ctx->fds[1], SD_SEND) == 0);
#else
    CHECK(shutdown(ctx->fds[1], SHUT_WR) == 0);
#endif
}
static void pr26_close_stress_reader(void *env) {
    pr26_keepalive_ctx *ctx = env;
    char b = 0;
    int r = pr26_read_byte_handle(ctx->fds[0], 5000000000LL, ctx->handle, &b);
    CHECK(r == 3 || r == 2);
}
static void test_netpoll_et_keepalive(void) {
    pr26_keepalive_ctx ctx = {.handle = 200, .rounds = 120};
    nonblocking_pair(ctx.fds);
    atomic_store_explicit(&pr26_handle_open, 1, memory_order_release);
#if !defined(_WIN32)
    int64_t arms_before = atomic_load_explicit(&tzr_netpoll_arm_syscalls, memory_order_relaxed);
#endif
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(pr26_keepalive_reader, &ctx);
    tsuzuri_tz_go(pr26_keepalive_writer, &ctx);
    join(scope);
#if !defined(_WIN32)
    int64_t arms_after = atomic_load_explicit(&tzr_netpoll_arm_syscalls, memory_order_relaxed);
    /* Reader (handle=200) registers permanently ONCE across 120+ EAGAIN waits; writer used
     * handle=0 in read_byte, so ensure reader's handle had no re-registrations. Test a second
     * dedicated handle-only run below with zero handle=0 waits. */
    CHECK(arms_after > arms_before);
#endif
    tzr_netpoll_close((intptr_t)ctx.fds[0]);
    tzr_netpoll_close((intptr_t)ctx.fds[1]);
    sock_close(ctx.fds[0]);
    sock_close(ctx.fds[1]);

    /* Pure Keep-Alive arm-syscall count check: host thread writes, tzroutine reads with handle=201. */
    sock ka[2];
    nonblocking_pair(ka);
    atomic_store_explicit(&pr26_handle_open, 1, memory_order_release);
#if !defined(_WIN32)
    int64_t ka_arms_before = atomic_load_explicit(&tzr_netpoll_arm_syscalls, memory_order_relaxed);
#endif
    pr26_keepalive_ctx ka_ctx = {.fds = {ka[0], ka[1]}, .handle = 201, .rounds = 100};
    scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(pr26_keepalive_reader, &ka_ctx);
    for (int i = 0; i < ka_ctx.rounds; i++) {
        while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
        char out = (char)(i & 0x7f);
        CHECK(sock_write(ka[1], &out) == 1);
        char echo = 0;
        for (;;) {
            int n = sock_read(ka[1], &echo);
            if (n == 1) break;
            CHECK(sock_would_block());
            tzr_os_yield();
        }
        CHECK(echo == out);
    }
    while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
    CHECK(sock_write(ka[1], "A") == 1 && sock_write(ka[1], "B") == 1);
    for (;;) {
        char ack = 0;
        if (sock_read(ka[1], &ack) == 1) { CHECK(ack == 'P'); break; }
        tzr_os_yield();
    }
    while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
    CHECK(sock_write(ka[1], "C") == 1);
    for (;;) {
        char ack = 0;
        if (sock_read(ka[1], &ack) == 1) { CHECK(ack == 'Q'); break; }
        tzr_os_yield();
    }
    while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
#if defined(_WIN32)
    CHECK(shutdown(ka[1], SD_SEND) == 0);
#else
    CHECK(shutdown(ka[1], SHUT_WR) == 0);
#endif
    join(scope);
#if !defined(_WIN32)
    int64_t ka_arms_delta = atomic_load_explicit(&tzr_netpoll_arm_syscalls, memory_order_relaxed) - ka_arms_before;
    CHECK(ka_arms_delta == 1); /* 1 permanent registration across 103 EAGAIN waits! */
#endif
    tzr_netpoll_close((intptr_t)ka[0]);
    sock_close(ka[0]);
    sock_close(ka[1]);

    /* Concurrent close + FD reuse stress (100 cycles). */
    for (int round = 0; round < 100; round++) {
        pr26_keepalive_ctx c = {.handle = 300 + round, .rounds = 0};
        nonblocking_pair(c.fds);
        atomic_store_explicit(&pr26_handle_open, 1, memory_order_release);
        scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(pr26_close_stress_reader, &c);
        while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
        atomic_store_explicit(&pr26_handle_open, 0, memory_order_release);
        tzr_netpoll_close((intptr_t)c.fds[0]);
        join(scope);
        sock_close(c.fds[0]);
        sock_close(c.fds[1]);
    }
    netpoll_settled();
    printf("netpoll et keepalive: ok\n");
}

/* GC22: three Gs hit EAGAIN on one empty socket; one parks, the peer sends 3 bytes in one write,
 * and the other two wait only after the preceding G has read its byte. Each must receive its byte
 * before the 5 s deadline (a single `ready` flag would still strand the third G). */
typedef struct {
    sock fds[2];
    int64_t handle;
    _Atomic int eagain;
    _Atomic int done;
    _Atomic int seen;
} gc22_shared_ctx;
typedef struct {
    gc22_shared_ctx *ctx;
    int turn;
} gc22_shared_arg;
static void gc22_shared_reader(void *env) {
    gc22_shared_arg *arg = env;
    gc22_shared_ctx *ctx = arg->ctx;
    char b = 0;
    CHECK(sock_read(ctx->fds[0], &b) == -1 && sock_would_block());
    atomic_fetch_add_explicit(&ctx->eagain, 1, memory_order_release);
    while (atomic_load_explicit(&ctx->done, memory_order_acquire) < arg->turn) tsuzuri_tz_yield();
    for (;;) {
        int32_t waited = tzr_netpoll_wait((intptr_t)ctx->fds[0], 0, 5000000000LL, pr26_open_cb, ctx->handle);
        CHECK(waited == 0);
        int n = sock_read(ctx->fds[0], &b);
        if (n == 1) break;
        CHECK(n == -1 && sock_would_block());
    }
    int bit = b - 'a';
    CHECK(bit >= 0 && bit < 3);
    atomic_fetch_or_explicit(&ctx->seen, 1 << bit, memory_order_relaxed);
    atomic_fetch_add_explicit(&ctx->done, 1, memory_order_release);
}
static void test_netpoll_shared(void) {
    for (int round = 0; round < 10; round++) {
        gc22_shared_ctx ctx = {.handle = 400 + round};
        gc22_shared_arg args[3] = {{&ctx, 0}, {&ctx, 1}, {&ctx, 2}};
        nonblocking_pair(ctx.fds);
        atomic_store_explicit(&pr26_handle_open, 1, memory_order_release);
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 3; i++) tsuzuri_tz_go(gc22_shared_reader, &args[i]);
        while (atomic_load_explicit(&ctx.eagain, memory_order_acquire) < 3
               || atomic_load_explicit(&tzr_sched.nnetwait, memory_order_acquire) < 1) {
            tzr_os_yield();
        }
#if defined(_WIN32)
        CHECK(send(ctx.fds[1], "abc", 3, 0) == 3);
#else
        CHECK(write(ctx.fds[1], "abc", 3) == 3);
#endif
        join(scope);
        CHECK(atomic_load_explicit(&ctx.done, memory_order_relaxed) == 3);
        CHECK(atomic_load_explicit(&ctx.seen, memory_order_relaxed) == 0x7);
        atomic_store_explicit(&pr26_handle_open, 0, memory_order_release);
        tzr_netpoll_close((intptr_t)ctx.fds[0]);
        sock_close(ctx.fds[0]);
        sock_close(ctx.fds[1]);
    }
    netpoll_settled();
    printf("netpoll shared: ok\n");
}

typedef struct {
    sock fds[2];
    int64_t handle;
    int64_t timeout;
    int expect_timeout;
} pr26_batch_item;
static _Atomic int64_t pr26_batch_done;
static void pr26_batch_worker(void *env) {
    pr26_batch_item *it = env;
    char b = 0;
    int r = pr26_read_byte_handle(it->fds[0], it->timeout, it->handle, &b);
    if (it->expect_timeout) {
        CHECK(r == 1);
    } else {
        CHECK(r == 0 && b == 'B');
    }
    atomic_fetch_add(&pr26_batch_done, 1);
}
static void test_netpoll_batch_and_local_timers(void) {
    /* 1. Direct unit check of the 4-ary min-heap primitives (runs on all hosts including Windows). */
    enum { HEAP_N = 200 };
    tzr_ptimer_entry heap[HEAP_N];
    uint64_t rng = 0x123456789abcdef1ULL;
    for (size_t i = 0; i < HEAP_N; i++) {
        int64_t w = (int64_t)(tzr_rand(&rng) % 1000000ULL) + 1;
        heap[i] = (tzr_ptimer_entry){.when = w, .pd = NULL, .seq = (uint64_t)i, .dir = 0, .pad = 0};
        tzr_pheap_up(heap, i);
    }
    int64_t prev = 0;
    size_t count = HEAP_N;
    while (count > 0) {
        CHECK(heap[0].when >= prev);
        prev = heap[0].when;
        heap[0] = heap[--count];
        if (count > 0) tzr_pheap_down(heap, count, 0);
    }
    for (size_t i = 0; i < HEAP_N; i++) {
        int64_t w = (int64_t)(tzr_rand(&rng) % 1000000ULL) + 1;
        heap[i] = (tzr_ptimer_entry){.when = w, .pd = NULL, .seq = (uint64_t)i, .dir = 0, .pad = 0};
    }
    tzr_pheap_rebuild(heap, HEAP_N);
    prev = 0;
    count = HEAP_N;
    while (count > 0) {
        CHECK(heap[0].when >= prev);
        prev = heap[0].when;
        heap[0] = heap[--count];
        if (count > 0) tzr_pheap_down(heap, count, 0);
    }

    /* 2. Batch wakeup of 64 timed sockets: on POSIX, socket deadlines use per-P local heaps so
     * global tzr_timers stays empty (0 contention on tzr_timers.lock). */
    enum { BATCH_N = 64 };
    pr26_batch_item items[BATCH_N];
    atomic_store_explicit(&pr26_handle_open, 1, memory_order_release);
    atomic_store(&pr26_batch_done, 0);
    for (int i = 0; i < BATCH_N; i++) {
        nonblocking_pair(items[i].fds);
        items[i].handle = 1000 + i;
        items[i].timeout = 5000000000LL;
        items[i].expect_timeout = 0;
    }
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < BATCH_N; i++) tsuzuri_tz_go(pr26_batch_worker, &items[i]);
    while (atomic_load(&tzr_sched.nnetwait) < BATCH_N) tzr_os_yield();
    CHECK(pending_timers() == 0); /* socket timeouts use per-P heaps and never touch global tzr_timers! */
    for (int i = 0; i < BATCH_N; i++) CHECK(sock_write(items[i].fds[1], "B") == 1);
    join(scope);
    CHECK(atomic_load(&pr26_batch_done) == BATCH_N);
    for (int i = 0; i < BATCH_N; i++) {
        tzr_netpoll_close((intptr_t)items[i].fds[0]);
        sock_close(items[i].fds[0]);
        sock_close(items[i].fds[1]);
    }

    /* 3. Mixed staggered timeouts + early readiness on per-P timers (forces heap compaction too). */
    enum { MIX_N = 32 };
    pr26_batch_item mix[MIX_N];
    atomic_store(&pr26_batch_done, 0);
    for (int i = 0; i < MIX_N; i++) {
        nonblocking_pair(mix[i].fds);
        mix[i].handle = 2000 + i;
        mix[i].expect_timeout = (i % 2 == 0);
        mix[i].timeout = mix[i].expect_timeout ? (int64_t)(5 + (i % 8) * 4) * 1000000LL : 5000000000LL;
    }
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < MIX_N; i++) tsuzuri_tz_go(pr26_batch_worker, &mix[i]);
    /* Read done before nnetwait: workers transition monotonically parked -> exited -> done,
     * so done + waiting can never double-count a worker and avoids hanging if a short timeout
     * fires before all 32 workers have simultaneously parked. */
    for (;;) {
        int64_t done = atomic_load(&pr26_batch_done);
        int64_t waiting = atomic_load(&tzr_sched.nnetwait);
        if (done + waiting >= MIX_N) break;
        tzr_os_yield();
    }
    for (int i = 1; i < MIX_N; i += 2) CHECK(sock_write(mix[i].fds[1], "B") == 1);
    join(scope);
    CHECK(atomic_load(&pr26_batch_done) == MIX_N);
    for (int i = 0; i < MIX_N; i++) {
        tzr_netpoll_close((intptr_t)mix[i].fds[0]);
        sock_close(mix[i].fds[0]);
        sock_close(mix[i].fds[1]);
    }
    netpoll_settled();
    printf("netpoll batch and local timers: ok\n");
}

/* PR21: high-concurrency socket scalability (500 concurrent connections with mixed data wakeup,
 * concurrent close, and timeout expiry), simultaneous read+write on the same socket (testing
 * Windows IOCP AFD mask upgrade via NtCancelIoFileEx and Linux io_uring multishot / epoll ET),
 * and backend selection verification (IOCP on Windows, io_uring or TSUZURI_NETPOLL=epoll on Linux). */
typedef struct {
    sock fds[2];
    int64_t handle;
    int mode; /* 0 = data ready, 1 = concurrent close, 2 = timeout */
} pr21_conn_item;
static _Atomic int pr21_open_flags[512];
static int32_t pr21_open_cb(int64_t handle, intptr_t descriptor) {
    (void)descriptor;
    int idx = (int)(handle - 5000);
    return idx >= 0 && idx < 512 && atomic_load_explicit(&pr21_open_flags[idx], memory_order_acquire) != 0;
}
static _Atomic int64_t pr21_counts[3];
static void pr21_conn_worker(void *env) {
    pr21_conn_item *it = env;
    int64_t timeout = it->mode == 2 ? 25000000LL : 5000000000LL;
    for (;;) {
        char b = 0;
        int n = sock_read(it->fds[0], &b);
        if (n == 1) {
            CHECK(it->mode == 0 && b == 'Z');
            atomic_fetch_add(&pr21_counts[0], 1);
            return;
        }
        if (n == 0) {
            CHECK(it->mode == 1);
            atomic_fetch_add(&pr21_counts[1], 1);
            return;
        }
        CHECK(sock_would_block());
        int32_t waited = tzr_netpoll_wait((intptr_t)it->fds[0], 0, timeout, pr21_open_cb, it->handle);
        CHECK(waited == 0 || waited == 1);
        if (waited == 1) {
            CHECK(it->mode == 2);
            atomic_fetch_add(&pr21_counts[2], 1);
            return;
        }
        if (!pr21_open_cb(it->handle, (intptr_t)it->fds[0])) {
            CHECK(it->mode == 1);
            atomic_fetch_add(&pr21_counts[1], 1);
            return;
        }
    }
}

typedef struct {
    sock fds[2];
    int64_t handle;
    _Atomic int reader_woke;
    _Atomic int writer_woke;
    size_t sent_before_block;
    _Atomic size_t extra_sent;
} pr21_duplex_ctx;
static void pr21_duplex_reader(void *env) {
    pr21_duplex_ctx *ctx = env;
    char b = 0;
    for (;;) {
        int n = sock_read(ctx->fds[0], &b);
        if (n == 1) {
            CHECK(b == 'R');
            atomic_store_explicit(&ctx->reader_woke, 1, memory_order_release);
            return;
        }
        CHECK(n < 0 && sock_would_block());
        CHECK(tzr_netpoll_wait((intptr_t)ctx->fds[0], 0, 5000000000LL, pr21_open_cb, ctx->handle) == 0);
    }
}
static void pr21_duplex_writer(void *env) {
    pr21_duplex_ctx *ctx = env;
    char chunk[4096];
    memset(chunk, 'W', sizeof chunk);
    int parked = 0;
    for (;;) {
#if defined(_WIN32)
        int n = send(ctx->fds[0], chunk, (int)sizeof chunk, 0);
#else
        ssize_t n = send(ctx->fds[0], chunk, sizeof chunk, 0);
#endif
        if (n > 0) {
            if (parked) {
                atomic_store_explicit(&ctx->writer_woke, 1, memory_order_release);
                return;
            }
            /* On Windows TCP loopback, queued bytes can move into the peer buffer between
             * pre-fill and writer startup; keep refilling until send actually blocks. */
            atomic_fetch_add_explicit(&ctx->extra_sent, (size_t)n, memory_order_release);
            continue;
        }
        CHECK(sock_would_block());
        parked = 1;
        CHECK(tzr_netpoll_wait((intptr_t)ctx->fds[0], 1, 5000000000LL, pr21_open_cb, ctx->handle) == 0);
    }
}

static void test_netpoll_high_concurrency_and_cancel(void) {
    /* 1. Verify active backend matches platform and TSUZURI_NETPOLL setting. */
    sock probe[2];
    nonblocking_pair(probe);
    atomic_store_explicit(&pr21_open_flags[0], 1, memory_order_release);
    void *scope = tsuzuri_tz_scope_enter();
    pr21_conn_item p0 = {.fds = {probe[0], probe[1]}, .handle = 5000, .mode = 0};
    atomic_store(&pr21_counts[0], 0);
    tsuzuri_tz_go(pr21_conn_worker, &p0);
    while (atomic_load(&tzr_sched.nnetwait) == 0) tzr_os_yield();
    CHECK(sock_write(probe[1], "Z") == 1);
    join(scope);
    tzr_netpoll_close((intptr_t)probe[0]);
    sock_close(probe[0]);
    sock_close(probe[1]);
    const char *backend = tzr_netpoll_backend_name();
#if defined(_WIN32)
    CHECK(strcmp(backend, "iocp") == 0);
#elif defined(__APPLE__) || defined(__FreeBSD__) || defined(__NetBSD__) || defined(__OpenBSD__)
    CHECK(strcmp(backend, "kqueue") == 0);
#elif defined(__linux__)
    const char *pref = getenv("TSUZURI_NETPOLL");
    if (pref != NULL && strcmp(pref, "epoll") == 0) CHECK(strcmp(backend, "epoll") == 0);
    else CHECK(strcmp(backend, "io_uring") == 0 || strcmp(backend, "epoll") == 0);
#endif

    /* 2. Up to 500 concurrent connections (raising RLIMIT_NOFILE on POSIX where permitted, or
     * scaling down if a sandbox caps FDs): 50% woken by data, 25% concurrent close, 25% timeout. */
    int n_conns = 500;
#if !defined(_WIN32)
    {
        struct rlimit rl;
        if (getrlimit(RLIMIT_NOFILE, &rl) == 0) {
            if (rl.rlim_cur != RLIM_INFINITY && rl.rlim_cur < 1400) {
                rlim_t target = 2048;
                if (rl.rlim_max != RLIM_INFINITY && rl.rlim_max < target) target = rl.rlim_max;
                if (target > rl.rlim_cur) {
                    rl.rlim_cur = target;
                    (void)setrlimit(RLIMIT_NOFILE, &rl);
                    (void)getrlimit(RLIMIT_NOFILE, &rl);
                }
            }
            if (rl.rlim_cur != RLIM_INFINITY && rl.rlim_cur < 1400) {
                int safe = ((int)rl.rlim_cur - 96) / 2;
                if (safe < 40) safe = 40;
                if (safe > n_conns) safe = n_conns;
                n_conns = (safe / 4) * 4;
            }
        }
    }
#endif
    int n_data = n_conns / 2;
    int n_close = n_conns / 4;
    int n_timeout = n_conns - n_data - n_close;
    pr21_conn_item *items = calloc((size_t)n_conns, sizeof *items);
    CHECK(items != NULL);
    for (int i = 0; i < 3; i++) atomic_store(&pr21_counts[i], 0);
    for (int i = 0; i < n_conns; i++) {
        nonblocking_pair(items[i].fds);
        items[i].handle = 5000 + i;
        items[i].mode = (i < n_data) ? 0 : (i < n_data + n_close) ? 1 : 2;
        atomic_store_explicit(&pr21_open_flags[i], 1, memory_order_release);
    }
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < n_conns; i++) tsuzuri_tz_go(pr21_conn_worker, &items[i]);
    /* Read timed_out before nnetwait so already-expired 25 ms workers do not stall waiting
     * for all n_conns workers to overlap in nnetwait at once. */
    for (;;) {
        int64_t timed_out = atomic_load(&pr21_counts[2]);
        int64_t waiting = atomic_load(&tzr_sched.nnetwait);
        if (timed_out + waiting >= n_conns) break;
        tzr_os_yield();
    }
    CHECK(pending_timers() == 0);
    for (int i = 0; i < n_data; i++) CHECK(sock_write(items[i].fds[1], "Z") == 1);
    for (int i = n_data; i < n_data + n_close; i++) {
        atomic_store_explicit(&pr21_open_flags[i], 0, memory_order_release);
        tzr_netpoll_close((intptr_t)items[i].fds[0]);
        sock_close(items[i].fds[0]);
    }
    join(scope);
    CHECK(atomic_load(&pr21_counts[0]) == n_data);
    CHECK(atomic_load(&pr21_counts[1]) == n_close);
    CHECK(atomic_load(&pr21_counts[2]) == n_timeout);
    for (int i = 0; i < n_conns; i++) {
        if (i < n_data || i >= n_data + n_close) {
            tzr_netpoll_close((intptr_t)items[i].fds[0]);
            sock_close(items[i].fds[0]);
        }
        sock_close(items[i].fds[1]);
    }
    free(items);

    /* 3. Simultaneous READ + WRITE waiters on the same socket (AFD mask upgrade / multishot). */
    pr21_duplex_ctx dup = {.handle = 5500};
    nonblocking_pair(dup.fds);
    atomic_store_explicit(&pr21_open_flags[500], 1, memory_order_release);
    atomic_store(&dup.reader_woke, 0);
    atomic_store(&dup.writer_woke, 0);
    atomic_store(&dup.extra_sent, 0);
    /* Fill fds[0]'s send buffer until non-blocking send hits EAGAIN / WSAEWOULDBLOCK. */
    char fill[16384];
    memset(fill, 'F', sizeof fill);
    dup.sent_before_block = 0;
    for (;;) {
#if defined(_WIN32)
        int n = send(dup.fds[0], fill, (int)sizeof fill, 0);
#else
        ssize_t n = send(dup.fds[0], fill, sizeof fill, 0);
#endif
        if (n > 0) {
            dup.sent_before_block += (size_t)n;
            continue;
        }
        CHECK(sock_would_block());
        break;
    }
    scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(pr21_duplex_reader, &dup);
    while (atomic_load(&tzr_sched.nnetwait) < 1) tzr_os_yield();
    tsuzuri_tz_go(pr21_duplex_writer, &dup);
    while (atomic_load(&tzr_sched.nnetwait) < 2) tzr_os_yield();
    /* Wake reader first while send buffer is still full. */
    CHECK(sock_write(dup.fds[1], "R") == 1);
    while (!atomic_load_explicit(&dup.reader_woke, memory_order_acquire)) tzr_os_yield();
    /* Now drain the send buffer on the peer so the writer wakes up. */
    char drain[16384];
    size_t drained = 0;
    while (!atomic_load_explicit(&dup.writer_woke, memory_order_acquire)
           || drained < dup.sent_before_block + atomic_load_explicit(&dup.extra_sent, memory_order_acquire)) {
#if defined(_WIN32)
        int n = recv(dup.fds[1], drain, (int)sizeof drain, 0);
#else
        ssize_t n = recv(dup.fds[1], drain, sizeof drain, 0);
#endif
        if (n > 0) drained += (size_t)n;
        else tzr_os_yield();
    }
    join(scope);
    tzr_netpoll_close((intptr_t)dup.fds[0]);
    sock_close(dup.fds[0]);
    sock_close(dup.fds[1]);
    netpoll_settled();
    printf("netpoll high concurrency and cancel (%s): ok\n", backend);
}

/* 32. DataChannel on the scheduler (TZ12): the block that the generated code makes (the header of ten
 * words, the lock and the two queues zero), its ring, its close by either end, its waits (a waiter
 * stops its G or its thread only), the deadlock verdict, and a wait while holding a Mutex. */
static struct tzr_dchan *dchan_make(uint64_t capacity, uint64_t item_size) {
    struct tzr_dchan *c = malloc(sizeof *c + capacity * (item_size ? item_size : 1));
    memset(c, 0xAB, sizeof *c + capacity * (item_size ? item_size : 1)); /* not zeroed, as tz.alloc */
    c->capacity = capacity;
    c->item_size = item_size;
    c->head = c->count = 0;
    c->senders = c->receivers = 1;
    c->owners = 2;
    memset(&c->lock, 0, sizeof c->lock);
    c->waiters[0] = c->waiters[1] = NULL;
    return c;
}
static void test_dchan_ring(void) {
    struct tzr_dchan *c = dchan_make(3, 8);
    for (int64_t round = 0; round < 10; round++) {
        for (int64_t i = 0; i < 3; i++) {
            int64_t v = round * 10 + i;
            CHECK(tsuzuri_channel_send(c, &v) == 0);
        }
        for (int64_t i = 0; i < 3; i++) {
            int64_t v = -1;
            CHECK(tsuzuri_channel_recv(c, &v) == 0 && v == round * 10 + i);
        }
    }
    /* zero-sized items count and move nothing */
    struct tzr_dchan *units = dchan_make(2, 0);
    CHECK(tsuzuri_channel_send(units, NULL) == 0 && tsuzuri_channel_send(units, NULL) == 0);
    CHECK(units->count == 2 && tsuzuri_channel_recv(units, NULL) == 0 && units->count == 1);
    /* the last sender closes it for the receivers once it is empty, and the last owner frees it */
    int64_t v = 7;
    CHECK(tsuzuri_channel_send(c, &v) == 0);
    tsuzuri_channel_clone_sender(c);
    CHECK(c->senders == 2 && c->owners == 3);
    CHECK(tsuzuri_channel_close(c, 0) == 0);
    CHECK(tsuzuri_channel_close(c, 0) == 0);
    CHECK(tsuzuri_channel_recv(c, &v) == 0 && v == 7);
    CHECK(tsuzuri_channel_recv(c, &v) == 1);
    CHECK(tsuzuri_channel_close(c, 1) == 1);
    /* without a receiver, a send keeps its item */
    struct tzr_dchan *d = dchan_make(1, 8);
    CHECK(tsuzuri_channel_close(d, 1) == 0);
    CHECK(tsuzuri_channel_send(d, &v) == 1);
    CHECK(tsuzuri_channel_close(d, 0) == 1);
    free(c);
    free(d);
    free(units);
    printf("DataChannel ring: ok\n");
}

typedef struct { struct tzr_dchan *c; int64_t count; _Atomic int64_t *sum; } dchan_job;
static void dchan_sender(void *env) {
    dchan_job *job = env;
    for (int64_t i = 1; i <= job->count; i++) CHECK(tsuzuri_channel_send(job->c, &i) == 0);
}
static void dchan_receiver(void *env) {
    dchan_job *job = env;
    int64_t v, local = 0;
    for (int64_t i = 0; i < job->count; i++) {
        CHECK(tsuzuri_channel_recv(job->c, &v) == 0);
        local += v;
    }
    atomic_fetch_add(job->sum, local);
}
/* Waits on both sides, with any number of Ps: the waiters are tzroutines, which wait without their
 * threads, so more of them than threads complete (with one P too). */
static void test_dchan_waits(void) {
    for (uint64_t capacity = 1; capacity <= 8; capacity *= 8) {
        struct tzr_dchan *c = dchan_make(capacity, 8);
        _Atomic int64_t sum = 0;
        dchan_job job = {c, 5000, &sum};
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < 16; i++) {
            tsuzuri_tz_go(dchan_sender, &job);
            tsuzuri_tz_go(dchan_receiver, &job);
        }
        join(scope);
        CHECK(atomic_load(&sum) == 16 * 5000 * 5001 / 2);
        free(c);
    }
    /* the thread that runs main waits too, as a pseudo-G */
    struct tzr_dchan *c = dchan_make(1, 8);
    _Atomic int64_t sum = 0;
    dchan_job job = {c, 3000, &sum};
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(dchan_sender, &job);
    dchan_receiver(&job);
    join(scope);
    CHECK(atomic_load(&sum) == 3000 * 3001 / 2);
    free(c);
    printf("DataChannel waits: ok\n");
}

/* The last sender wakes every receiver that waits for an item; the last receiver every sender that
 * waits for room, which keeps its item. */
static _Atomic int dchan_closed_seen;
static void dchan_waiting_receiver(void *env) {
    int64_t v;
    CHECK(tsuzuri_channel_recv(env, &v) == 1);
    atomic_fetch_add(&dchan_closed_seen, 1);
}
static void dchan_waiting_sender(void *env) {
    int64_t v = 9;
    CHECK(tsuzuri_channel_send(env, &v) == 1);
    atomic_fetch_add(&dchan_closed_seen, 1);
}
static int dchan_waiters(struct tzr_dchan *c, int side) {
    tzr_lock_acquire(&c->lock);
    int n = 0;
    for (tzr_dwaiter *w = c->waiters[side]; w; w = w->next) n++;
    tzr_lock_release(&c->lock);
    return n;
}
static void test_dchan_close(void) {
    struct tzr_dchan *c = dchan_make(1, 8);
    atomic_store(&dchan_closed_seen, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 3; i++) tsuzuri_tz_go(dchan_waiting_receiver, c);
    while (dchan_waiters(c, 0) < 3) tzr_os_yield();
    CHECK(tsuzuri_channel_close(c, 0) == 0);
    join(scope);
    CHECK(atomic_load(&dchan_closed_seen) == 3);
    CHECK(tsuzuri_channel_close(c, 1) == 1);
    free(c);
    struct tzr_dchan *d = dchan_make(1, 8);
    int64_t v = 1;
    CHECK(tsuzuri_channel_send(d, &v) == 0); /* full */
    atomic_store(&dchan_closed_seen, 0);
    scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 3; i++) tsuzuri_tz_go(dchan_waiting_sender, d);
    while (dchan_waiters(d, 1) < 3) tzr_os_yield();
    CHECK(tsuzuri_channel_close(d, 1) == 0);
    join(scope);
    CHECK(atomic_load(&dchan_closed_seen) == 3);
    CHECK(tsuzuri_channel_close(d, 0) == 1);
    free(d);
    printf("DataChannel close: ok\n");
}

/* A tzroutine may wait on a DataChannel while it holds a Mutex (the old pool's lock refused it). */
static _Atomic uint32_t dchan_mutex;
static void dchan_locked_receiver(void *env) {
    CHECK(tsuzuri_tz_mutex32_lock(&dchan_mutex) == 0);
    int64_t v = 0;
    CHECK(tsuzuri_channel_recv(env, &v) == 0 && v == 42);
    tsuzuri_tz_mutex32_unlock(&dchan_mutex);
}
static void dchan_late_sender(void *env) {
    CHECK(tsuzuri_tz_sleep(2000000) == 0);
    int64_t v = 42;
    CHECK(tsuzuri_channel_send(env, &v) == 0);
}
static void test_dchan_lock(void) {
    struct tzr_dchan *c = dchan_make(1, 8);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(dchan_locked_receiver, c);
    tsuzuri_tz_go(dchan_late_sender, c);
    join(scope);
    free(c);
    printf("DataChannel in a lock: ok\n");
}

#if !defined(_WIN32)
/* Everybody waits: the detector reports the DataChannel wait and the operation returns 2. */
static void dchan_deadlock_body(void) {
    start_watchdog();
    struct tzr_dchan *c = dchan_make(1, 8);
    int64_t v;
    _exit(tsuzuri_channel_recv(c, &v) == 2 ? 48 : 1);
}
#endif
static void test_dchan_deadlock(void) {
#if !defined(_WIN32)
    int s = run_child("child-dchan-deadlock");
    CHECK_EXITED(s, 48);
#endif
    printf("DataChannel deadlock: ok\n");
}

/* TZ10: a request of sysmon (made by hand here) makes the G that checks yield, takes itself back,
 * and leaves the global count at 0; a check without a request, or on a pseudo-G, does nothing.
 * Sysmon takes back the request of a P that it sees between two Gs, and a scan that saw p so before
 * this G started there can take back the request made here: then the check takes nothing, and the G
 * asks again (sysmon asks again 10 ms later in the same case). */
static void preempt_ask(tzr_p *p) { (void)tzr_preempt_ask(p); }
static _Atomic int preempt_flag_moved;
static void preempt_flag_body(void *env) {
    (void)env;
    for (int round = 0; round < 100; round++) {
        tsuzuri_tz_preempt_check(&tsuzuri_tz_preempt_pending); /* nobody asked (unless sysmon did, if the OS stopped the thread) */
        for (int attempt = 0;; attempt++) {
            tzr_p *p = tzr_this_m()->p;
            uint32_t tick = atomic_load(&p->schedtick);
            preempt_ask(p);
            tsuzuri_tz_preempt_check(&tsuzuri_tz_preempt_pending); /* yields: back on another P, or on p after another start there */
            tzr_p *now = tzr_this_m()->p;
            if (now != p || atomic_load(&p->schedtick) != tick) break;
            CHECK(attempt < 100); /* a stale scan took the request back */
        }
        atomic_fetch_add(&preempt_flag_moved, 1);
    }
}
static void test_preempt_flag(void) {
    atomic_store(&preempt_flag_moved, 0);
    tsuzuri_tz_preempt_check(&tsuzuri_tz_preempt_pending); /* a pseudo-G */
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 4; i++) tsuzuri_tz_go(preempt_flag_body, NULL);
    join(scope);
    CHECK(atomic_load(&preempt_flag_moved) == 400);
    CHECK(atomic_load(&tsuzuri_tz_preempt_pending) == 0);
    printf("preempt flag: ok\n");
}

/* TZ10: with every P running a G that never waits and checks only when the global count says so
 * (as the generated code does), a G that sleeps 10 ms at a time still wakes, 50 times in a row,
 * while they run: sysmon asks them to yield. Without the requests it would never run again (the
 * watchdog ends the case). Afterwards the count goes back to 0. Lower bounds only. */
static _Atomic int preempt_busy_stop;
static _Atomic int64_t preempt_busy_checks;
static void preempt_busy(void *env) {
    (void)env;
    uint64_t x = 1;
    while (!atomic_load_explicit(&preempt_busy_stop, memory_order_relaxed)) {
        for (int i = 0; i < 1000; i++) x = x * 6364136223846793005ULL + 1442695040888963407ULL;
        if (atomic_load_explicit(&tsuzuri_tz_preempt_pending, memory_order_relaxed)) {
            atomic_fetch_add(&preempt_busy_checks, 1);
            tsuzuri_tz_preempt_check(&tsuzuri_tz_preempt_pending);
        }
    }
    CHECK(x != 0);
}
static void preempt_ticker(void *env) {
    int64_t *wakes = env;
    for (int i = 0; i < 50; i++) {
        CHECK(tsuzuri_tz_sleep(10000000) == 0);
        (*wakes)++;
    }
    atomic_store(&preempt_busy_stop, 1);
}
static void test_preempt_sysmon(void) {
    start_watchdog();
    atomic_store(&preempt_busy_stop, 0);
    atomic_store(&preempt_busy_checks, 0);
    int64_t wakes = 0;
    void *scope = tsuzuri_tz_scope_enter();
    for (int64_t i = 0; i < tsuzuri_tz_max_procs(); i++) tsuzuri_tz_go(preempt_busy, NULL);
    tsuzuri_tz_go(preempt_ticker, &wakes);
    join(scope);
    CHECK(wakes == 50);
    CHECK(atomic_load(&preempt_busy_checks) > 0);
    for (int i = 0; i < 2000 && atomic_load(&tsuzuri_tz_preempt_pending) != 0; i++) block_ms(1);
    CHECK(atomic_load(&tsuzuri_tz_preempt_pending) == 0);
    printf("preempt sysmon: %lld checks\n", (long long)atomic_load(&preempt_busy_checks));
}

/* A request whose G ends without a check: when every P is idle sysmon clears it before it sleeps, or
 * the count would stay up and keep every check on its slow path. */
static void preempt_ask_and_leave(void *env) {
    (void)env;
    preempt_ask(tzr_this_m()->p);
}
static void test_preempt_idle(void) {
    for (int round = 0; round < 50; round++) {
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(preempt_ask_and_leave, NULL);
        join(scope);
        for (int i = 0; i < 2000 && atomic_load(&tsuzuri_tz_preempt_pending) != 0; i++) block_ms(1);
        CHECK(atomic_load(&tsuzuri_tz_preempt_pending) == 0);
    }
    printf("preempt idle: ok\n");
}

/* TZ10 Phase 2: functions of the section of generated code stand for what the compiler emits. A loop
 * without calls there is stopped by sysmon's signal; the same loop elsewhere (the runtime's code) is
 * not. The stopped G keeps every register: a computation with many live integer and floating-point
 * values gives the same result as on a thread that nobody stops. */
#if defined(TZR_ASYNC)
#if defined(__APPLE__)
#define GENERATED __attribute__((section("__TEXT,__tz_text,regular,pure_instructions"), noinline))
#else
#define GENERATED __attribute__((section("tz_text"), noinline))
#endif
#if defined(__linux__) && defined(__aarch64__)
#include <sys/auxv.h>
#include <sys/prctl.h>
#if !defined(HWCAP_SVE)
#define HWCAP_SVE (1UL << 22)
#endif
#if !defined(HWCAP2_SME)
#define HWCAP2_SME (1UL << 23)
#endif
#if !defined(PR_SVE_GET_VL)
#define PR_SVE_GET_VL 51
#endif
#endif
/* Linux aarch64 with SME keeps Phase 1 only (every signal frame has a ZA record, which the probe
 * refuses): the cases of Phase 2 say so and check nothing. Taken from the CPU, not from the runtime,
 * so that a probe that fails elsewhere still fails them. */
static int async_skipped(const char *name) {
#if defined(__linux__) && defined(__aarch64__)
    if (getauxval(AT_HWCAP2) & HWCAP2_SME) {
        printf("%s: Phase 1 only (SME)\n", name);
        return 1;
    }
#endif
    (void)name;
    return 0;
}
static _Atomic int async_stop;
/* SIGURGs that reach the handler the program had before the runtime's (main installs it first): only
 * the ones that are not sysmon's. */
static _Atomic int urgent_foreign;
static void urgent_counted(int sig) {
    (void)sig;
    atomic_fetch_add(&urgent_foreign, 1);
}
GENERATED static uint64_t async_spin(_Atomic int *stop) {
    uint64_t x = 1;
    while (!atomic_load_explicit(stop, memory_order_relaxed)) x = x * 6364136223846793005ULL + 1442695040888963407ULL;
    return x;
}
static void async_spinner(void *env) {
    (void)env;
    CHECK(async_spin(&async_stop) != 0);
}
static void async_ticker(void *env) {
    int64_t *wakes = env;
    for (int i = 0; i < 20; i++) {
        CHECK(tsuzuri_tz_sleep(10000000) == 0);
        (*wakes)++;
    }
    atomic_store(&async_stop, 1);
}
static void test_preempt_async(void) {
    if (async_skipped("preempt async")) return;
    start_watchdog();
    atomic_store(&async_stop, 0);
    uint64_t before = atomic_load(&tzr_async.yielded);
    int64_t wakes = 0;
    void *scope = tsuzuri_tz_scope_enter();
    for (int64_t i = 0; i < tsuzuri_tz_max_procs(); i++) tsuzuri_tz_go(async_spinner, NULL);
    tsuzuri_tz_go(async_ticker, &wakes);
    join(scope);
    CHECK(wakes == 20);
    CHECK(atomic_load(&tzr_async.yielded) > before);
    /* PM13: TZ10 Phase 2 asynchronous preemption (`SIGURG`) also stops and resumes Class 0 stacks. */
    atomic_store(&async_stop, 0);
    uint64_t before_tiered = atomic_load(&tzr_async.yielded);
    wakes = 0;
    scope = tsuzuri_tz_scope_enter();
    for (int64_t i = 0; i < tsuzuri_tz_max_procs(); i++)
        tsuzuri_tz_spawn_sized(async_spinner, NULL, 36 * 1024);
    tsuzuri_tz_spawn_sized(async_ticker, &wakes, 36 * 1024);
    join(scope);
    CHECK(wakes == 20);
    CHECK(atomic_load(&tzr_async.yielded) > before_tiered);
    printf("preempt async: %llu stops\n", (unsigned long long)(atomic_load(&tzr_async.yielded) - before));
}

/* Integer and floating-point accumulators that stay in registers across the whole loop. */
GENERATED static void async_mix(int64_t rounds, uint64_t *ints, double *floats) {
    uint64_t a = 1, b = 2, c = 3, d = 4, e = 5, f = 6, g = 7, h = 8;
    double p = 1.0, q = 0.5, r = 0.25, s = 0.125, t = 3.0, u = 5.0, v = 7.0, w = 11.0;
    for (int64_t i = 0; i < rounds; i++) {
        a = a * 6364136223846793005ULL + 1442695040888963407ULL;
        b ^= a >> 7;
        c += b * 3;
        d = (d << 1) ^ c;
        e += d >> 3;
        f ^= e * 5;
        g += f >> 11;
        h ^= g + a;
        p = p * 0.999999 + (double)(a & 1023) * 1e-6;
        q = q * 0.999998 + (double)(b & 511) * 1e-6;
        r = r + p * 1e-9 - q * 1e-9;
        s = s * 0.5 + r;
        t = t + s * 1e-12;
        u = u * 1.0000001 - t * 1e-15;
        v = v + (double)(h & 7);
        w = w - (double)(g & 3) * 0.5;
    }
    ints[0] = a ^ b ^ c ^ d;
    ints[1] = e ^ f ^ g ^ h;
    floats[0] = p + q + r + s;
    floats[1] = t + u + v + w;
}
typedef struct { uint64_t ints[2]; double floats[2]; } async_mixed;
static void async_mixer(void *env) {
    async_mixed *out = env;
    async_mix(40000000, out->ints, out->floats);
}
static void test_preempt_async_values(void) {
    if (async_skipped("preempt async values")) return;
    async_mixed expected;
    async_mix(40000000, expected.ints, expected.floats); /* on the main thread: never stopped */
    /* G68: the loops have a fixed length and sysmon's signal has its own clock, so on a busy machine
     * every kernel can end before a signal reaches it. Only then is the same work done again, at most
     * ATTEMPTS times; the values are compared every time. */
    enum { N = 6, ATTEMPTS = 8 };
    uint64_t stops = 0;
    int attempt = 0;
    while (stops == 0 && attempt < ATTEMPTS) {
        attempt++;
        uint64_t before = atomic_load(&tzr_async.yielded);
        async_mixed results[N];
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < N; i++) tsuzuri_tz_go(async_mixer, &results[i]);
        join(scope);
        for (int i = 0; i < N; i++) {
            CHECK(results[i].ints[0] == expected.ints[0] && results[i].ints[1] == expected.ints[1]);
            CHECK(memcmp(results[i].floats, expected.floats, sizeof expected.floats) == 0);
        }
        stops = atomic_load(&tzr_async.yielded) - before;
    }
    /* the comparison holds only for a kernel that was stopped */
    CHECK(stops > 0);
    printf("preempt async values: %llu stops (attempt %d of %d)\n", (unsigned long long)stops, attempt, ATTEMPTS);
}

#if defined(__linux__) && defined(__aarch64__)
/* Linux aarch64 with SVE: a loop of the section that holds a predicate and a vector register of SVE
 * (live from its first SVE instruction until a system call, so the kernel's frame has them) is
 * stopped, and goes on with both, maybe on another thread. Returns the lanes and predicate bits that
 * changed: 0. */
uint64_t async_sve_spin(_Atomic int *stop);
__asm__(".pushsection tz_text,\"ax\",%progbits\n"
        ".arch_extension sve\n"
        ".p2align 2\n"
        ".type async_sve_spin, %function\n"
        "async_sve_spin:\n"
        "    ptrue p6.s, vl3\n"
        "    index z23.s, #1, #3\n"
        "1:  ldr w1, [x0]\n"
        "    cbz w1, 1b\n"
        "    ptrue p7.b\n"
        "    index z24.s, #1, #3\n"
        "    cmpne p5.s, p7/z, z23.s, z24.s\n"
        "    cntp x2, p7, p5.s\n"
        "    ptrue p4.s, vl3\n"
        "    eor p3.b, p7/z, p6.b, p4.b\n"
        "    cntp x3, p7, p3.b\n"
        "    add x0, x2, x3\n"
        "    ret\n"
        ".size async_sve_spin, .-async_sve_spin\n"
        ".popsection\n");
static void async_sve_spinner(void *env) {
    (void)env;
    CHECK(async_sve_spin(&async_stop) == 0);
}
static void test_preempt_async_sve(void) {
    if (async_skipped("preempt async sve")) return;
    if (!(getauxval(AT_HWCAP) & HWCAP_SVE)) {
        printf("preempt async sve: no SVE\n");
        return;
    }
    /* the kernel's records fit in __reserved, with room for its end and extra records, up to 768-bit
     * vectors: longer live ones are not stopped */
    int vl = (int)prctl(PR_SVE_GET_VL) & 0xffff;
    if (vl > 96) {
        printf("preempt async sve: vector length %d bytes, too long to stop\n", vl);
        return;
    }
    start_watchdog();
    atomic_store(&async_stop, 0);
    uint64_t before = atomic_load(&tzr_async.yielded);
    int64_t wakes = 0;
    void *scope = tsuzuri_tz_scope_enter();
    for (int64_t i = 0; i < tsuzuri_tz_max_procs(); i++) tsuzuri_tz_go(async_sve_spinner, NULL);
    tsuzuri_tz_go(async_ticker, &wakes);
    join(scope);
    CHECK(wakes == 20);
    CHECK(atomic_load(&tzr_async.yielded) > before);
    printf("preempt async sve: %llu stops, vector length %d bytes\n",
           (unsigned long long)(atomic_load(&tzr_async.yielded) - before), vl);
}
#else
static void test_preempt_async_sve(void) { printf("preempt async sve: not Linux aarch64\n"); }
#endif

/* The same loop in the runtime's code: sysmon's signals arrive (one more spinner than Ps waits for a
 * P, so sysmon asks), and none stops it. The spinners go on until sysmon has sent a few signals, not
 * until a time, so that one that starts late still spins while they come (60 s at most, and then the
 * check of the signals fails). */
typedef struct { uint64_t signals; int64_t limit; } async_runtime_goal;
static uint64_t async_spin_runtime(const async_runtime_goal *goal) {
    uint64_t x = 1;
    while (atomic_load(&tzr_async.signals) < goal->signals && tzr_nanotime() < goal->limit)
        for (int i = 0; i < 1000; i++) x = x * 6364136223846793005ULL + 1442695040888963407ULL;
    return x;
}
static void async_runtime_spinner(void *env) {
    CHECK(async_spin_runtime(env) != 0);
}
static void test_preempt_async_runtime(void) {
    if (async_skipped("preempt async runtime")) return;
    uint64_t stops = atomic_load(&tzr_async.stopped), signals = atomic_load(&tzr_async.signals);
    int foreign = atomic_load(&urgent_foreign);
    async_runtime_goal goal = {signals + 5, tzr_nanotime() + 60000000000LL};
    void *scope = tsuzuri_tz_scope_enter();
    for (int64_t i = 0; i <= tsuzuri_tz_max_procs(); i++) tsuzuri_tz_go(async_runtime_spinner, &goal);
    join(scope);
    CHECK(atomic_load(&tzr_async.signals) >= goal.signals);
    CHECK(atomic_load(&tzr_async.stopped) == stops);
    /* sysmon's signals that stopped nothing are not the program's; a SIGURG of its own still is */
    CHECK(atomic_load(&urgent_foreign) == foreign);
    raise(SIGURG);
    CHECK(atomic_load(&urgent_foreign) == foreign + 1);
    printf("preempt async runtime: %llu signals, no stop\n", (unsigned long long)(atomic_load(&tzr_async.signals) - signals));
}

/* A program that ignores SIGURG and left SA_SIGINFO in the flags: the runtime's handler passes a
 * SIGURG of the program's own to that disposition, which calls nothing (SIG_IGN shares the union
 * with sa_sigaction). */
static void urgent_nothing(void *env) { (void)env; }
static void urgent_ignored_body(void) {
    struct sigaction ignored;
    memset(&ignored, 0, sizeof ignored);
    ignored.sa_handler = SIG_IGN;
    ignored.sa_flags = SA_SIGINFO;
    sigemptyset(&ignored.sa_mask);
    sigaction(SIGURG, &ignored, NULL);
    void *scope = tsuzuri_tz_scope_enter(); /* the first spawn starts sysmon, which installs its handler */
    tsuzuri_tz_go(urgent_nothing, NULL);
    join(scope);
    for (int i = 0; i < 2000 && !atomic_load(&tzr_async.enabled); i++) {
        struct timespec t = {0, 1000000};
        nanosleep(&t, NULL);
    }
    if (!atomic_load(&tzr_async.enabled)) _exit(3);
    raise(SIGURG);
    _exit(48);
}
/* A handler of the program's own without SA_RESTART and with SIGUSR1 in its mask: the runtime passes
 * it the SIGURGs with SIGUSR1 blocked, and a read that one interrupts fails with EINTR, as before the
 * runtime's handler. The signals go on until the read returns: one that comes before the read starts
 * only runs the handler. */
static _Atomic int urgent_masked, urgent_sent, urgent_returned;
static void urgent_checked(int sig) {
    (void)sig;
    sigset_t now;
    pthread_sigmask(SIG_BLOCK, NULL, &now);
    if (sigismember(&now, SIGUSR1) == 1) atomic_store(&urgent_masked, 1);
    atomic_fetch_add(&urgent_foreign, 1);
}
static int urgent_pipe[2];
static void *urgent_poke(void *reader) {
    struct timespec t = {0, 20000000};
    for (int i = 0; i < 250; i++) {
        nanosleep(&t, NULL);
        if (atomic_load(&urgent_returned)) break;
        atomic_fetch_add(&urgent_sent, 1);
        pthread_kill(*(pthread_t *)reader, SIGURG);
    }
    char byte = 1;
    (void)!write(urgent_pipe[1], &byte, 1); /* ends a read that was restarted instead */
    return NULL;
}
static void urgent_forward_body(void) {
    struct sigaction checked;
    memset(&checked, 0, sizeof checked);
    checked.sa_handler = urgent_checked;
    sigemptyset(&checked.sa_mask);
    sigaddset(&checked.sa_mask, SIGUSR1);
    checked.sa_flags = 0;
    sigaction(SIGURG, &checked, NULL);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(urgent_nothing, NULL);
    join(scope);
    for (int i = 0; i < 2000 && !atomic_load(&tzr_async.enabled); i++) {
        struct timespec t = {0, 1000000};
        nanosleep(&t, NULL);
    }
    if (!atomic_load(&tzr_async.enabled) || pipe(urgent_pipe) != 0) _exit(3);
    pthread_t self = pthread_self(), poker;
    if (pthread_create(&poker, NULL, urgent_poke, &self) != 0) _exit(3);
    char byte;
    ssize_t n = read(urgent_pipe[0], &byte, 1);
    int interrupted = n < 0 && errno == EINTR;
    atomic_store(&urgent_returned, 1);
    pthread_join(poker, NULL);
    /* a signal still pending is handled when this system call returns */
    struct timespec t = {0, 10000000};
    nanosleep(&t, NULL);
    /* SIGURGs that come while one is pending merge into one: at most as many calls as signals sent */
    int calls = atomic_load(&urgent_foreign);
    _exit(interrupted && calls >= 1 && calls <= atomic_load(&urgent_sent) && atomic_load(&urgent_masked) ? 49 : 4);
}
/* The runtime's handler installed and sysmon running: the first spawn starts both. */
static void urgent_runtime_ready(void) {
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(urgent_nothing, NULL);
    join(scope);
    for (int i = 0; i < 2000 && !atomic_load(&tzr_async.enabled); i++) {
        struct timespec t = {0, 1000000};
        nanosleep(&t, NULL);
    }
    if (!atomic_load(&tzr_async.enabled)) _exit(3);
}
static void urgent_install(void (*handler)(int), int flags) {
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_handler = handler;
    sigemptyset(&action.sa_mask);
    action.sa_flags = flags;
    sigaction(SIGURG, &action, NULL);
}

/* A SIGURG of the program's own between the publication of a resume frame and the signal that
 * tzr_async_entry sends itself goes to the program's handler, and resumes nothing. */
static _Atomic int urgent_window_ok;
static void urgent_window_g(void *env) {
    (void)env;
    tzr_m *m = tzr_this_m();
    _Alignas(64) unsigned char space[sizeof(tzr_async_frame) + 64];
    tzr_async_frame *frame = (tzr_async_frame *)space;
    memset(space, 0, sizeof space);
    frame->magic = TZR_ASYNC_MAGIC;
    atomic_store(&m->async_resume, frame);
    raise(SIGURG);
    atomic_store(&m->async_resume, NULL);
    atomic_store(&urgent_window_ok, frame->magic == TZR_ASYNC_MAGIC && atomic_load(&urgent_foreign) == 1);
}
static void urgent_window_body(void) {
    urgent_install(urgent_counted, SA_RESTART);
    urgent_runtime_ready();
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(urgent_window_g, NULL);
    join(scope);
    _exit(atomic_load(&urgent_window_ok) ? 50 : 4);
}

/* A handler of the program's own with SA_RESETHAND runs once, however many SIGURGs come. Linux only:
 * macOS's sigaction does not report SA_RESETHAND in the action that it returns. */
static void urgent_oneshot_body(void) {
    urgent_install(urgent_counted, SA_RESETHAND);
    urgent_runtime_ready();
    raise(SIGURG);
    raise(SIGURG);
    _exit(atomic_load(&urgent_foreign) == 1 ? 51 : 4);
}

/* A kick of sysmon that comes after the G entered a blocking call (sysmon saw it running just
 * before) sends nothing: a read in the call, under a handler without SA_RESTART, is not cut short. */
static tzr_p *urgent_kicked_p;
static _Atomic int urgent_reading;
static void *urgent_kicker(void *env) {
    (void)env;
    while (!atomic_load(&urgent_reading)) {
    }
    struct timespec t = {0, 50000000};
    nanosleep(&t, NULL);
    tzr_async_kick(urgent_kicked_p);
    t.tv_nsec = 200000000;
    nanosleep(&t, NULL);
    char byte = 1;
    (void)!write(urgent_pipe[1], &byte, 1);
    return NULL;
}
static _Atomic int urgent_read;
static void urgent_syscall_g(void *env) {
    (void)env;
    urgent_kicked_p = tzr_this_m()->p;
    tsuzuri_tz_blocking_enter();
    atomic_store(&urgent_reading, 1);
    char byte;
    ssize_t n = read(urgent_pipe[0], &byte, 1);
    tsuzuri_tz_blocking_exit();
    atomic_store(&urgent_read, (int)n);
}
static void urgent_syscall_body(void) {
    urgent_install(urgent_counted, 0);
    urgent_runtime_ready();
    if (pipe(urgent_pipe) != 0) _exit(3);
    pthread_t kicker;
    if (pthread_create(&kicker, NULL, urgent_kicker, NULL) != 0) _exit(3);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(urgent_syscall_g, NULL);
    join(scope);
    pthread_join(kicker, NULL);
    _exit(atomic_load(&urgent_read) == 1 && atomic_load(&urgent_foreign) == 0 ? 52 : 4);
}
/* The kick reads the gate open and is paused (sysmon descheduled) before it sends; meanwhile the G
 * enters a blocking call. It waits for the signal and its handler, however long the pause, so a read
 * in the call under a handler without SA_RESTART is not cut short. */
static _Atomic int urgent_pause_armed, urgent_pause_reached, urgent_kick_go;
static void urgent_kick_pause(void) {
    if (!atomic_load(&urgent_pause_armed)) return;
    atomic_store(&urgent_pause_reached, 1);
    struct timespec t = {0, 100000000};
    nanosleep(&t, NULL);
}
static void *urgent_paused_kicker(void *env) {
    (void)env;
    while (!atomic_load(&urgent_kick_go)) {
    }
    atomic_store(&urgent_pause_armed, 1);
    tzr_async_kick(urgent_kicked_p);
    struct timespec t = {0, 200000000};
    nanosleep(&t, NULL);
    char byte = 1;
    (void)!write(urgent_pipe[1], &byte, 1);
    return NULL;
}
static void urgent_paused_g(void *env) {
    (void)env;
    urgent_kicked_p = tzr_this_m()->p;
    atomic_store(&urgent_kick_go, 1);
    while (!atomic_load(&urgent_pause_reached)) {
    }
    tsuzuri_tz_blocking_enter();
    char byte;
    ssize_t n = read(urgent_pipe[0], &byte, 1);
    tsuzuri_tz_blocking_exit();
    atomic_store(&urgent_read, (int)n);
}
static void urgent_paused_body(void) {
    urgent_install(urgent_counted, 0);
    urgent_runtime_ready();
    if (pipe(urgent_pipe) != 0) _exit(3);
    pthread_t kicker;
    if (pthread_create(&kicker, NULL, urgent_paused_kicker, NULL) != 0) _exit(3);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(urgent_paused_g, NULL);
    join(scope);
    pthread_join(kicker, NULL);
    _exit(atomic_load(&urgent_read) == 1 && atomic_load(&urgent_foreign) == 0 ? 53 : 4);
}

/* A handler of the program's own with SA_NODEFER runs with SIGURG unblocked. */
static _Atomic int urgent_unblocked;
static void urgent_nodefer(int sig) {
    (void)sig;
    sigset_t now;
    pthread_sigmask(SIG_BLOCK, NULL, &now);
    if (sigismember(&now, SIGURG) == 0) atomic_store(&urgent_unblocked, 1);
    atomic_fetch_add(&urgent_foreign, 1);
}
static void urgent_nodefer_body(void) {
    urgent_install(urgent_nodefer, SA_NODEFER);
    urgent_runtime_ready();
    raise(SIGURG);
    _exit(atomic_load(&urgent_foreign) == 1 && atomic_load(&urgent_unblocked) ? 54 : 4);
}

static void test_preempt_async_edges(void) {
    if (async_skipped("preempt async edges")) return;
    CHECK_EXITED(run_child("child-urgent-window"), 50);
#if !defined(__APPLE__)
    CHECK_EXITED(run_child("child-urgent-oneshot"), 51);
#endif
    CHECK_EXITED(run_child("child-urgent-syscall"), 52);
    CHECK_EXITED(run_child("child-urgent-paused"), 53);
    CHECK_EXITED(run_child("child-urgent-nodefer"), 54);
    printf("preempt async edges: ok\n");
}
static void test_preempt_async_forward(void) {
    if (async_skipped("preempt async forward")) return;
    CHECK_EXITED(run_child("child-urgent-forward"), 49);
    printf("preempt async forward: ok\n");
}
static void test_preempt_async_ignored(void) {
    if (async_skipped("preempt async ignored")) return;
    CHECK_EXITED(run_child("child-urgent-ignored"), 48);
    printf("preempt async ignored: ok\n");
}
#else
static void test_preempt_async(void) { printf("preempt async: not built (Phase 1 only)\n"); }
static void test_preempt_async_values(void) { printf("preempt async values: not built\n"); }
static void test_preempt_async_sve(void) { printf("preempt async sve: not built\n"); }
static void test_preempt_async_runtime(void) { printf("preempt async runtime: not built\n"); }
static void test_preempt_async_ignored(void) { printf("preempt async ignored: not built\n"); }
static void test_preempt_async_forward(void) { printf("preempt async forward: not built\n"); }
static void test_preempt_async_edges(void) { printf("preempt async edges: not built\n"); }
static void urgent_kick_pause(void) {}
#endif

/* ---------------------------------------------------------------- W12 callback scopes & pseudo-Gs */

static _Atomic int w12_child_done;
static void w12_slow_child(void *env) {
    (void)env;
    CHECK(tsuzuri_tz_sleep(15000000) == 0);
    atomic_store(&w12_child_done, 1);
}
static void w12_host_thread_body(void) {
    void *scope = tsuzuri_tz_callback_scope_enter();
    CHECK(scope != NULL);
    tsuzuri_tz_go(w12_slow_child, NULL);
    tsuzuri_tz_callback_scope_leave(scope);
    CHECK(atomic_load(&w12_child_done) == 1);
}
#if defined(_WIN32)
static DWORD WINAPI w12_host_thread_win(LPVOID p) { (void)p; w12_host_thread_body(); return 0; }
#else
static void *w12_host_thread_posix(void *p) { (void)p; w12_host_thread_body(); return NULL; }
#endif
static void test_callback_scope_host_thread(void) {
    atomic_store(&w12_child_done, 0);
#if defined(_WIN32)
    HANDLE th = CreateThread(NULL, 0, w12_host_thread_win, NULL, 0, NULL);
    CHECK(th != NULL && WaitForSingleObject(th, INFINITE) == WAIT_OBJECT_0 && CloseHandle(th));
#else
    pthread_t th;
    CHECK(pthread_create(&th, NULL, w12_host_thread_posix, NULL) == 0 && pthread_join(th, NULL) == 0);
#endif
    CHECK(atomic_load(&w12_child_done) == 1);
    printf("callback scope host thread: ok\n");
}

static _Atomic int w12_m_nested_ok;
static void w12_on_m_check(void *env) {
    (void)env;
    void *inner = tsuzuri_tz_callback_scope_enter();
    CHECK(inner == NULL);
    tsuzuri_tz_go(w12_slow_child, NULL);
    tsuzuri_tz_callback_scope_leave(inner);
    atomic_store(&w12_m_nested_ok, 1);
}
static void test_callback_scope_nested(void) {
    atomic_store(&w12_child_done, 0);
    atomic_store(&w12_m_nested_ok, 0);
    void *outer = tsuzuri_tz_scope_enter();
    void *nested = tsuzuri_tz_callback_scope_enter();
    CHECK(nested == NULL);
    tsuzuri_tz_go(w12_slow_child, NULL);
    tsuzuri_tz_callback_scope_leave(nested);
    tsuzuri_tz_boundary_leave(outer);
    CHECK(atomic_load(&w12_child_done) == 1);

    atomic_store(&w12_child_done, 0);
    outer = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(w12_on_m_check, NULL);
    tsuzuri_tz_boundary_leave(outer);
    CHECK(atomic_load(&w12_m_nested_ok) == 1 && atomic_load(&w12_child_done) == 1);
    printf("callback scope nested: ok\n");
}

static _Atomic int w12_outside_ready, w12_outside_exit;
static void w12_outside_idler(void) {
    void *scope = tsuzuri_tz_callback_scope_enter();
    CHECK(scope != NULL);
    tsuzuri_tz_callback_scope_leave(scope);
    atomic_store(&w12_outside_ready, 1);
    while (!atomic_load(&w12_outside_exit)) block_ms(5);
}
#if defined(_WIN32)
static DWORD WINAPI w12_outside_win(LPVOID p) { (void)p; w12_outside_idler(); return 0; }
#else
static void *w12_outside_posix(void *p) { (void)p; w12_outside_idler(); return NULL; }
#endif
static void pseudo_outside_body(void) {
    start_watchdog();
    atomic_store(&w12_outside_ready, 0);
    atomic_store(&w12_outside_exit, 0);
#if defined(_WIN32)
    HANDLE th = CreateThread(NULL, 0, w12_outside_win, NULL, 0, NULL);
    CHECK(th != NULL);
#else
    pthread_t th;
    CHECK(pthread_create(&th, NULL, w12_outside_posix, NULL) == 0);
#endif
    while (!atomic_load(&w12_outside_ready)) tzr_os_yield();
    void *scope = tsuzuri_tz_scope_enter();
    tzr_chan *c = chan_make(8, 0);
    int64_t v = 0;
    int status = tsuzuri_tz_chan_recv(c, &v, 1);
    atomic_store(&w12_outside_exit, 1);
#if defined(_WIN32)
    CHECK(WaitForSingleObject(th, INFINITE) == WAIT_OBJECT_0 && CloseHandle(th));
#else
    CHECK(pthread_join(th, NULL) == 0);
#endif
    (void)scope;
    _exit(status == TZR_DEADLOCK ? 55 : 4);
}
static void test_pseudo_outside_detector(void) {
    CHECK_EXITED(run_child("child-pseudo-outside"), 55);
    printf("pseudo outside detector: ok\n");
}

static _Atomic int w12_unentered_ready;
static void w12_unentered_sender(tzr_chan *c) {
    (void)tsuzuri_tz_count();
    (void)tzr_current(); /* registers a pseudo-G without entering a boundary */
    atomic_store(&w12_unentered_ready, 1);
    block_ms(15);
    int64_t v = 99;
    CHECK(tsuzuri_tz_chan_send(c, &v, 1) == TZR_OK);
}
#if defined(_WIN32)
static DWORD WINAPI w12_unentered_win(LPVOID p) { w12_unentered_sender(p); return 0; }
#else
static void *w12_unentered_posix(void *p) { w12_unentered_sender(p); return NULL; }
#endif
static void test_pseudo_without_entry(void) {
    atomic_store(&w12_unentered_ready, 0);
    tzr_chan *c = chan_make(8, 0);
#if defined(_WIN32)
    HANDLE th = CreateThread(NULL, 0, w12_unentered_win, c, 0, NULL);
    CHECK(th != NULL);
#else
    pthread_t th;
    CHECK(pthread_create(&th, NULL, w12_unentered_posix, c) == 0);
#endif
    while (!atomic_load(&w12_unentered_ready)) tzr_os_yield();
    void *scope = tsuzuri_tz_scope_enter();
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK && v == 99);
    tsuzuri_tz_boundary_leave(scope);
#if defined(_WIN32)
    CHECK(WaitForSingleObject(th, INFINITE) == WAIT_OBJECT_0 && CloseHandle(th));
#else
    CHECK(pthread_join(th, NULL) == 0);
#endif
    free(c);
    printf("pseudo without entry: ok\n");
}

static _Atomic int w12_reenter_ready;
static _Atomic int w12_reenter_go;
static void w12_reenter_sender(tzr_chan *c) {
    (void)tzr_current();
    atomic_store(&w12_reenter_ready, 1);
    while (!atomic_load(&w12_reenter_go)) tzr_os_yield();
    for (int64_t i = 1; i <= 1000; i++) {
        CHECK(tsuzuri_tz_chan_send(c, &i, 1) == TZR_OK);
    }
}
#if defined(_WIN32)
static DWORD WINAPI w12_reenter_win(LPVOID p) { w12_reenter_sender(p); return 0; }
#else
static void *w12_reenter_posix(void *p) { w12_reenter_sender(p); return NULL; }
#endif
static void test_pseudo_reenters_runtime(void) {
    atomic_store(&w12_reenter_ready, 0);
    atomic_store(&w12_reenter_go, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_boundary_leave(scope); /* main pseudo-G is now outside == 1 */
    tzr_chan *c = chan_make(8, 0);
#if defined(_WIN32)
    HANDLE th = CreateThread(NULL, 0, w12_reenter_win, c, 0, NULL);
    CHECK(th != NULL);
#else
    pthread_t th;
    CHECK(pthread_create(&th, NULL, w12_reenter_posix, c) == 0);
#endif
    while (!atomic_load(&w12_reenter_ready)) tzr_os_yield();
    (void)tzr_current(); /* re-enters runtime from outside == 1 before sender parks */
    atomic_store(&w12_reenter_go, 1);
    int64_t sum = 0;
    for (int i = 0; i < 1000; i++) {
        int64_t v = 0;
        CHECK(tsuzuri_tz_chan_recv(c, &v, 1) == TZR_OK);
        sum += v;
    }
    CHECK(sum == 500500);
#if defined(_WIN32)
    CHECK(WaitForSingleObject(th, INFINITE) == WAIT_OBJECT_0 && CloseHandle(th));
#else
    CHECK(pthread_join(th, NULL) == 0);
#endif
    tzr_mutex_lock(&tzr_sched.lock);
    CHECK(tzr_sched.npseudo_running >= 0 && tzr_sched.npseudo_parked == 0);
    tzr_mutex_unlock(&tzr_sched.lock);
    free(c);
    printf("pseudo reenters runtime: ok\n");
}

/* ---------------------------------------------------------------- anchors (W23) */

static const uint8_t anchor_desc_i64 = 0;
static const uint8_t anchor_desc_str = 0;
static _Atomic int64_t anchor_live_allocs;
static _Atomic int64_t anchor_drops;

static void *anchor_test_alloc(int64_t size) {
    void *p = malloc((size_t)(size > 0 ? size : 1));
    CHECK(p != NULL);
    atomic_fetch_add(&anchor_live_allocs, 1);
    return p;
}

static void anchor_test_free(void *p) {
    if (p == NULL) return;
    atomic_fetch_sub(&anchor_live_allocs, 1);
    free(p);
}

static void anchor_box_drop(void *box) {
    atomic_fetch_add(&anchor_drops, 1);
    anchor_test_free(box);
}

static int64_t anchor_new_i64(int64_t v) {
    int64_t *box = anchor_test_alloc(sizeof(int64_t));
    *box = v;
    return tsuzuri_tz_anchor_create(box, &anchor_desc_i64, anchor_box_drop, anchor_test_alloc, anchor_test_free);
}

static void test_anchor_tokens(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    void *box = NULL;
    CHECK(tsuzuri_tz_anchor_begin(0, &anchor_desc_i64, 0, &box) == 1);
    CHECK(tsuzuri_tz_anchor_begin(-1, &anchor_desc_i64, 0, &box) == 1);
    CHECK(tsuzuri_tz_anchor_begin(0x0001000001000001LL, &anchor_desc_i64, 0, &box) == 1);

    int64_t tok = anchor_new_i64(42);
    CHECK(tok > 0);
    CHECK(tsuzuri_tz_anchor_begin(tok, &anchor_desc_str, 0, &box) == 2); /* WrongType */
    CHECK(tsuzuri_tz_anchor_begin(tok, &anchor_desc_i64, 0, &box) == 0);
    CHECK(*(int64_t *)box == 42);
    CHECK(tsuzuri_tz_anchor_end(tok, 0) == 1);
    tsuzuri_tz_anchor_release(tok);
    CHECK(atomic_load(&anchor_drops) == 1);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    CHECK(tsuzuri_tz_anchor_begin(tok, &anchor_desc_i64, 0, &box) == 1); /* Stale */
    printf("anchor tokens: ok\n");
}

static void test_anchor_nested(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    int64_t a = anchor_new_i64(10);
    int64_t b = anchor_new_i64(20);
    void *ba = NULL, *ba2 = NULL, *bb = NULL;
    /* read inside read -> ok */
    CHECK(tsuzuri_tz_anchor_begin(a, &anchor_desc_i64, 0, &ba) == 0);
    CHECK(tsuzuri_tz_anchor_begin(a, &anchor_desc_i64, 0, &ba2) == 0);
    /* update inside read -> Busy (4) */
    CHECK(tsuzuri_tz_anchor_begin(a, &anchor_desc_i64, 1, &ba2) == 4);
    /* different anchor update inside read -> ok */
    CHECK(tsuzuri_tz_anchor_begin(b, &anchor_desc_i64, 1, &bb) == 0);
    *(int64_t *)bb = 25;
    CHECK(tsuzuri_tz_anchor_end(b, 1) == 1);
    CHECK(tsuzuri_tz_anchor_end(a, 0) == 1);
    CHECK(tsuzuri_tz_anchor_end(a, 0) == 1);

    /* read/update inside update -> Busy (4) */
    CHECK(tsuzuri_tz_anchor_begin(a, &anchor_desc_i64, 1, &ba) == 0);
    CHECK(tsuzuri_tz_anchor_begin(a, &anchor_desc_i64, 0, &ba2) == 4);
    CHECK(tsuzuri_tz_anchor_begin(a, &anchor_desc_i64, 1, &ba2) == 4);
    CHECK(tsuzuri_tz_anchor_end(a, 1) == 1);

    tsuzuri_tz_anchor_release(a);
    tsuzuri_tz_anchor_release(b);
    CHECK(atomic_load(&anchor_drops) == 2 && atomic_load(&anchor_live_allocs) == 0);
    printf("anchor nested: ok\n");
}

static int64_t g_reenter_tok;
static int32_t g_reenter_status;
static void anchor_reenter_drop(void *box) {
    void *inner = NULL;
    g_reenter_status = tsuzuri_tz_anchor_begin(g_reenter_tok, &anchor_desc_i64, 0, &inner);
    atomic_fetch_add(&anchor_drops, 1);
    anchor_test_free(box);
}

static void test_anchor_dying(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    /* (a) owner dropped during nested read: value survives until outer read ends */
    int64_t rtok = anchor_new_i64(77);
    void *r1 = NULL, *r2 = NULL;
    CHECK(tsuzuri_tz_anchor_begin(rtok, &anchor_desc_i64, 0, &r1) == 0);
    CHECK(tsuzuri_tz_anchor_begin(rtok, &anchor_desc_i64, 0, &r2) == 0);
    tsuzuri_tz_anchor_release(rtok);
    CHECK(atomic_load(&anchor_drops) == 0);
    CHECK(*(int64_t *)r1 == 77);
    void *r3 = NULL;
    CHECK(tsuzuri_tz_anchor_begin(rtok, &anchor_desc_i64, 0, &r3) == 1); /* new read sees Stale */
    CHECK(tsuzuri_tz_anchor_end(rtok, 0) == 0);
    CHECK(atomic_load(&anchor_drops) == 0);
    CHECK(tsuzuri_tz_anchor_end(rtok, 0) == 0);
    CHECK(atomic_load(&anchor_drops) == 1 && atomic_load(&anchor_live_allocs) == 0);

    /* (b) Drop re-entering on its own token sees Stale */
    int64_t *rebox = anchor_test_alloc(sizeof(int64_t));
    *rebox = 99;
    g_reenter_status = -1;
    g_reenter_tok = tsuzuri_tz_anchor_create(rebox, &anchor_desc_i64, anchor_reenter_drop, anchor_test_alloc, anchor_test_free);
    tsuzuri_tz_anchor_release(g_reenter_tok);
    CHECK(g_reenter_status == 1);
    CHECK(atomic_load(&anchor_drops) == 2 && atomic_load(&anchor_live_allocs) == 0);

    /* (c) owner dropped during update: end returns 0 without double-dropping box */
    int64_t utok = anchor_new_i64(55);
    void *ubox = NULL;
    CHECK(tsuzuri_tz_anchor_begin(utok, &anchor_desc_i64, 1, &ubox) == 0);
    tsuzuri_tz_anchor_release(utok);
    CHECK(atomic_load(&anchor_drops) == 2); /* runtime must NOT drop moved-from box */
    CHECK(tsuzuri_tz_anchor_end(utok, 1) == 0);
    CHECK(atomic_load(&anchor_drops) == 2);
    anchor_test_free(ubox);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    printf("anchor dying: ok\n");
}

static void test_anchor_reset_epoch(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    int64_t first = anchor_new_i64(1);
    tsuzuri_tz_anchor_release(first);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    int64_t second = anchor_new_i64(2);
    /* Same slot index (1), bumped table epoch: first token must be Stale! */
    CHECK((first & 0xFFFFFF) == (second & 0xFFFFFF));
    CHECK(first != second);
    void *box = NULL;
    CHECK(tsuzuri_tz_anchor_begin(first, &anchor_desc_i64, 0, &box) == 1);
    CHECK(tsuzuri_tz_anchor_begin(second, &anchor_desc_i64, 0, &box) == 0 && *(int64_t *)box == 2);
    CHECK(tsuzuri_tz_anchor_end(second, 0) == 1);
    tsuzuri_tz_anchor_release(second);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    printf("anchor reset epoch: ok\n");
}

static void test_anchor_generation_retire(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    int64_t keep = anchor_new_i64(100); /* keep table alive so epoch stays fixed */
    tzr_anchor_gen_max = 4;
    int64_t old[4];
    for (int i = 0; i < 4; i++) {
        old[i] = anchor_new_i64(i);
        CHECK((old[i] & 0xFFFFFF) == 2); /* slot index 1 -> idx+1 == 2 */
        tsuzuri_tz_anchor_release(old[i]);
    }
    int64_t after_retire = anchor_new_i64(999);
    CHECK((after_retire & 0xFFFFFF) == 3); /* slot 1 retired, so slot 2 (idx+1 == 3) is used */
    void *box = NULL;
    for (int i = 0; i < 4; i++) {
        CHECK(tsuzuri_tz_anchor_begin(old[i], &anchor_desc_i64, 0, &box) == 1);
    }
    tzr_anchor_gen_max = 0xFFFFFFu;
    tsuzuri_tz_anchor_release(after_retire);
    tsuzuri_tz_anchor_release(keep);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    printf("anchor generation retire: ok\n");
}

enum { ANCHOR_THREADS = 8 };
static _Atomic int64_t anchor_thread_tokens[ANCHOR_THREADS];
static _Atomic int anchor_threads_ready;
static _Atomic int anchor_threads_done;

static void anchor_thread_body(int me) {
    int64_t mine = anchor_new_i64(100 + me);
    atomic_store(&anchor_thread_tokens[me], mine);
    atomic_fetch_add(&anchor_threads_ready, 1);
    while (atomic_load(&anchor_threads_ready) < ANCHOR_THREADS) tzr_os_yield();
    for (int j = 0; j < ANCHOR_THREADS; j++) {
        void *box = NULL;
        int64_t tok = atomic_load(&anchor_thread_tokens[j]);
        int32_t st = tsuzuri_tz_anchor_begin(tok, &anchor_desc_i64, 0, &box);
        int32_t st_wrong_ty = tsuzuri_tz_anchor_begin(tok, &anchor_desc_str, 0, &box);
        if (j == me) {
            CHECK(st == 0 && *(int64_t *)box == 100 + me);
            CHECK(tsuzuri_tz_anchor_end(tok, 0) == 1);
            CHECK(st_wrong_ty == 2);
        } else {
            /* Spec 2 order: WrongThread (3) precedes WrongType (2)! */
            CHECK(st == 3 && st_wrong_ty == 3);
        }
    }
    atomic_fetch_add(&anchor_threads_done, 1);
    while (atomic_load(&anchor_threads_done) < ANCHOR_THREADS) tzr_os_yield();
    tsuzuri_tz_anchor_release(mine);
}
#if defined(_WIN32)
static DWORD WINAPI anchor_thread_win(LPVOID p) { anchor_thread_body((int)(intptr_t)p); return 0; }
#else
static void *anchor_thread_posix(void *p) { anchor_thread_body((int)(intptr_t)p); return NULL; }
#endif

static void test_anchor_threads(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    atomic_store(&anchor_threads_ready, 0);
    atomic_store(&anchor_threads_done, 0);
#if defined(_WIN32)
    HANDLE th[ANCHOR_THREADS];
    for (int i = 0; i < ANCHOR_THREADS; i++) {
        th[i] = CreateThread(NULL, 0, anchor_thread_win, (LPVOID)(intptr_t)i, 0, NULL);
        CHECK(th[i] != NULL);
    }
    for (int i = 0; i < ANCHOR_THREADS; i++) {
        CHECK(WaitForSingleObject(th[i], INFINITE) == WAIT_OBJECT_0 && CloseHandle(th[i]));
    }
#else
    pthread_t th[ANCHOR_THREADS];
    for (int i = 0; i < ANCHOR_THREADS; i++) {
        CHECK(pthread_create(&th[i], NULL, anchor_thread_posix, (void *)(intptr_t)i) == 0);
    }
    for (int i = 0; i < ANCHOR_THREADS; i++) {
        CHECK(pthread_join(th[i], NULL) == 0);
    }
#endif
    CHECK(atomic_load(&anchor_drops) == ANCHOR_THREADS);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    printf("anchor threads: ok\n");
}

/* ---------------------------------------------------------------- shared anchors (M09 Phase 3) */

static int64_t anchor_new_shared_i64(int64_t v) {
    int64_t *box = anchor_test_alloc(sizeof(int64_t));
    *box = v;
    return tsuzuri_tz_anchor_create_shared(box, &anchor_desc_i64, anchor_box_drop, anchor_test_alloc, anchor_test_free);
}

enum { SHARED_READERS = 2 };
static _Atomic int64_t shared_token;
static _Atomic int shared_reading; /* the readers that hold a borrow */
static _Atomic int shared_retired; /* the anchor was retired while they held it */
static _Atomic int shared_failures;

/* A thread that has not joined the runtime: it begins a read, keeps the borrow while another thread
 * retires the anchor, and ends the read afterwards. */
static void shared_reader_body(void) {
    int64_t tok = atomic_load(&shared_token);
    void *box = NULL;
    void *slot = NULL;
    if (tsuzuri_tz_anchor_begin_shared(tok, &anchor_desc_i64, &box, &slot) != 0) {
        atomic_fetch_add(&shared_failures, 1);
        atomic_fetch_add(&shared_reading, 1);
        return;
    }
    atomic_fetch_add(&shared_reading, 1);
    while (!atomic_load(&shared_retired)) tzr_os_yield();
    /* The borrow that began before the retirement still reads the value, which nothing has dropped
     * while this thread holds it; a read that begins now is Stale. */
    if (*(int64_t *)box != 4242) atomic_fetch_add(&shared_failures, 1);
    if (atomic_load(&anchor_drops) != 0) atomic_fetch_add(&shared_failures, 1);
    void *again = NULL;
    void *again_slot = NULL;
    if (tsuzuri_tz_anchor_begin_shared(tok, &anchor_desc_i64, &again, &again_slot) != 1) atomic_fetch_add(&shared_failures, 1);
    tsuzuri_tz_anchor_end_shared(tok, slot);
}
#if defined(_WIN32)
static DWORD WINAPI shared_reader_win(LPVOID p) { (void)p; shared_reader_body(); return 0; }
#else
static void *shared_reader_posix(void *p) { (void)p; shared_reader_body(); return NULL; }
#endif

/* `by_token` 0: the owner's drop retires the anchor. 1: the owner detached it, its drop leaves it, and
 * Anchor.release_shared retires it by its token. Either way two readers of other threads hold a borrow
 * across the retirement, and the value is dropped once, after the last of them ends. */
static void shared_retire_under_readers(int by_token) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    atomic_store(&shared_reading, 0);
    atomic_store(&shared_retired, 0);
    atomic_store(&shared_failures, 0);
    int64_t tok = anchor_new_shared_i64(4242);
    CHECK(tok > 0);
    atomic_store(&shared_token, tok);
#if defined(_WIN32)
    HANDLE th[SHARED_READERS];
    for (int i = 0; i < SHARED_READERS; i++) {
        th[i] = CreateThread(NULL, 0, shared_reader_win, NULL, 0, NULL);
        CHECK(th[i] != NULL);
    }
#else
    pthread_t th[SHARED_READERS];
    for (int i = 0; i < SHARED_READERS; i++) {
        CHECK(pthread_create(&th[i], NULL, shared_reader_posix, NULL) == 0);
    }
#endif
    while (atomic_load(&shared_reading) < SHARED_READERS) tzr_os_yield();
    CHECK(atomic_load(&shared_failures) == 0);
    void *box = NULL;
    void *slot = NULL;
    if (by_token) {
        /* A token that still has its owner is not released by its number. */
        CHECK(tsuzuri_tz_anchor_release_shared(tok) == 0);
        tsuzuri_tz_anchor_detach(tok);
        /* The drop of the owner that gave the anchor up leaves it readable. */
        tsuzuri_tz_anchor_release(tok);
        CHECK(tsuzuri_tz_anchor_begin_shared(tok, &anchor_desc_i64, &box, &slot) == 0);
        CHECK(*(int64_t *)box == 4242);
        tsuzuri_tz_anchor_end_shared(tok, slot);
        CHECK(tsuzuri_tz_anchor_release_shared(tok) == 1);
        CHECK(tsuzuri_tz_anchor_release_shared(tok) == 0);
    } else {
        tsuzuri_tz_anchor_release(tok);
    }
    /* Retired under two borrows: no new read begins, and the value is still there for the readers. */
    CHECK(tsuzuri_tz_anchor_begin_shared(tok, &anchor_desc_i64, &box, &slot) == 1);
    CHECK(atomic_load(&anchor_drops) == 0);
    CHECK(atomic_load(&anchor_live_allocs) > 0);
    atomic_store(&shared_retired, 1);
#if defined(_WIN32)
    for (int i = 0; i < SHARED_READERS; i++) {
        CHECK(WaitForSingleObject(th[i], INFINITE) == WAIT_OBJECT_0 && CloseHandle(th[i]));
    }
#else
    for (int i = 0; i < SHARED_READERS; i++) CHECK(pthread_join(th[i], NULL) == 0);
#endif
    CHECK(atomic_load(&shared_failures) == 0);
    CHECK(atomic_load(&anchor_drops) == 1);
    CHECK(atomic_load(&anchor_live_allocs) == 0);
    CHECK(tsuzuri_tz_anchor_begin_shared(tok, &anchor_desc_i64, &box, &slot) == 1);
}

static void test_anchor_shared(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    /* The two kinds of anchor do not read each other, and a shared one checks its type. */
    int64_t shared = anchor_new_shared_i64(7);
    int64_t own = anchor_new_i64(8);
    void *box = NULL;
    void *slot = NULL;
    CHECK(tsuzuri_tz_anchor_begin_shared(shared, &anchor_desc_str, &box, &slot) == 2);
    CHECK(tsuzuri_tz_anchor_begin(shared, &anchor_desc_i64, 0, &box) == 2);
    CHECK(tsuzuri_tz_anchor_begin_shared(own, &anchor_desc_i64, &box, &slot) == 2);
    CHECK(tsuzuri_tz_anchor_begin_shared(shared, &anchor_desc_i64, &box, &slot) == 0);
    CHECK(*(int64_t *)box == 7);
    tsuzuri_tz_anchor_end_shared(shared, slot);
    /* Only a shared anchor is detached: an anchor of one thread keeps its owner's drop. */
    tsuzuri_tz_anchor_detach(own);
    tsuzuri_tz_anchor_release(own);
    tsuzuri_tz_anchor_release(shared);
    CHECK(atomic_load(&anchor_drops) == 2 && atomic_load(&anchor_live_allocs) == 0);
    shared_retire_under_readers(0);
    shared_retire_under_readers(1);
    printf("anchor shared: ok\n");
}

/* GB37: while any shared anchor lives, deadlock is not reported; releasing the last one triggers
 * deadlock detection and wakes the parked waiter with TZR_DEADLOCK. */
static _Atomic int shared_dl_ready;
static _Atomic int shared_dl_released;
static _Atomic int shared_dl_woke;
static _Atomic int shared_dl_premature;
static int64_t shared_dl_tok1;
static int64_t shared_dl_tok2;

static void shared_dl_releaser(void) {
    /* Never enter the runtime from this host thread: only create/release shared anchors. */
    while (!atomic_load(&shared_dl_ready)) tzr_os_yield();
    block_ms(25);
    if (atomic_load(&shared_dl_woke)) atomic_store(&shared_dl_premature, 1);
    tsuzuri_tz_anchor_release(shared_dl_tok1);
    block_ms(25);
    if (atomic_load(&shared_dl_woke)) atomic_store(&shared_dl_premature, 1);
    atomic_store(&shared_dl_released, 1);
    tsuzuri_tz_anchor_release(shared_dl_tok2);
}
#if defined(_WIN32)
static DWORD WINAPI shared_dl_win(LPVOID p) { (void)p; shared_dl_releaser(); return 0; }
#else
static void *shared_dl_posix(void *p) { (void)p; shared_dl_releaser(); return NULL; }
#endif

static void anchor_shared_deadlock_body(void) {
    start_watchdog();
    atomic_store(&shared_dl_ready, 0);
    atomic_store(&shared_dl_released, 0);
    atomic_store(&shared_dl_woke, 0);
    atomic_store(&shared_dl_premature, 0);
    shared_dl_tok1 = anchor_new_shared_i64(1);
    shared_dl_tok2 = anchor_new_shared_i64(2);
#if defined(_WIN32)
    HANDLE th = CreateThread(NULL, 0, shared_dl_win, NULL, 0, NULL);
    CHECK(th != NULL);
#else
    pthread_t th;
    CHECK(pthread_create(&th, NULL, shared_dl_posix, NULL) == 0);
#endif
    void *scope = tsuzuri_tz_scope_enter();
    tzr_chan *c = chan_make(8, 0);
    atomic_store(&shared_dl_ready, 1);
    int64_t v = 0;
    int status = tsuzuri_tz_chan_recv(c, &v, 1);
    int released = atomic_load(&shared_dl_released);
    atomic_store(&shared_dl_woke, 1);
#if defined(_WIN32)
    CHECK(WaitForSingleObject(th, INFINITE) == WAIT_OBJECT_0 && CloseHandle(th));
#else
    CHECK(pthread_join(th, NULL) == 0);
#endif
    (void)scope;
    int ok = status == TZR_DEADLOCK && released == 1 && atomic_load(&shared_dl_premature) == 0;
    _exit(ok ? 56 : 5);
}

static void test_anchor_shared_deadlock(void) {
    CHECK_EXITED(run_child("child-anchor-shared-deadlock"), 56);
    printf("anchor shared deadlock: ok\n");
}

/* ---------------------------------------------------------------- GC19: wake idle P after handoff, yield, inject */

static _Atomic int gc19_inject_arm;
static _Atomic int gc19_inject_paused;
static _Atomic int gc19_inj_go;
static void gc19_inject_pause(void) {
    if (!atomic_exchange(&gc19_inject_arm, 0)) return;
    atomic_store(&gc19_inject_paused, 1);
    atomic_store(&gc19_inj_go, 1);
    int64_t deadline = tzr_nanotime() + 10000000000LL;
    while (atomic_load(&tzr_sched.npidle) == 0 && tzr_nanotime() < deadline) tzr_os_yield();
}

static _Atomic int gc19_blockers_ready;
static _Atomic int gc19_a_ready;
static _Atomic int gc19_b_spawned;
static _Atomic int gc19_child_ran;
static _Atomic int gc19_done;
static tzr_chan *gc19_lock_ch;

static void gc19_wait_flag(_Atomic int *flag) {
    int64_t deadline = tzr_nanotime() + 10000000000LL;
    while (!atomic_load(flag)) {
        CHECK(tzr_nanotime() < deadline);
        tzr_os_yield();
    }
}

static void gc19_extra_blocker(void *env) {
    (void)env;
    atomic_fetch_add(&gc19_blockers_ready, 1);
    gc19_wait_flag(&gc19_done);
}

static void gc19_handoff_child(void *env) {
    (void)env;
    atomic_store(&gc19_child_ran, 1);
}

static void gc19_handoff_a(void *env) {
    int locked = (int)(uintptr_t)env;
    atomic_store(&gc19_a_ready, 1);
    gc19_wait_flag(&gc19_b_spawned);
    if (locked) {
        tsuzuri_tz_lock_thread();
        int64_t v = 0;
        CHECK(tsuzuri_tz_chan_recv(gc19_lock_ch, &v, 1) == TZR_OK);
        tsuzuri_tz_unlock_thread();
    } else {
        tsuzuri_tz_blocking_enter();
        gc19_wait_flag(&gc19_done);
        tsuzuri_tz_blocking_exit();
    }
}

static void gc19_handoff_b(void *env) {
    int locked = (int)(uintptr_t)env;
    gc19_wait_flag(&gc19_a_ready);
    while (atomic_load(&gc19_blockers_ready) < tzr_sched.nprocs - 2) tzr_os_yield();
    tsuzuri_tz_go(gc19_handoff_child, NULL);
    atomic_store(&gc19_b_spawned, 1);
    gc19_wait_flag(&gc19_child_ran);
    atomic_store(&gc19_done, 1);
    if (locked) {
        int64_t v = 1;
        CHECK(tsuzuri_tz_chan_send(gc19_lock_ch, &v, 1) == TZR_OK);
    }
}

static void test_blocking_handoff_ring(void) {
    tzr_start();
    if (tzr_sched.nprocs < 2) {
        printf("blocking handoff ring: skipped (P=%d)\n", tzr_sched.nprocs);
        return;
    }
    for (int locked = 0; locked < 2; locked++) {
        atomic_store(&gc19_blockers_ready, 0);
        atomic_store(&gc19_a_ready, 0);
        atomic_store(&gc19_b_spawned, 0);
        atomic_store(&gc19_child_ran, 0);
        atomic_store(&gc19_done, 0);
        gc19_lock_ch = chan_make(8, 0);
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < tzr_sched.nprocs - 2; i++) tsuzuri_tz_go(gc19_extra_blocker, NULL);
        tsuzuri_tz_go(gc19_handoff_a, (void *)(uintptr_t)locked);
        tsuzuri_tz_go(gc19_handoff_b, (void *)(uintptr_t)locked);
        tsuzuri_tz_boundary_leave(scope);
        CHECK(atomic_load(&gc19_child_ran) == 1);
        free(gc19_lock_ch);
    }
    printf("blocking handoff ring: ok\n");
}

static _Atomic int gc19_yield_c_ran;
static _Atomic int gc19_yield_a_back;

static void gc19_yield_child(void *env) {
    (void)env;
    atomic_store(&gc19_yield_c_ran, 1);
    gc19_wait_flag(&gc19_yield_a_back);
}

static void gc19_yield_parent(void *env) {
    (void)env;
    /* Wait until the other P is idle, suppress tzr_wakep via nmspinning during spawn, then yield. */
    int64_t deadline = tzr_nanotime() + 10000000000LL;
    while (atomic_load(&tzr_sched.npidle) == 0 && tzr_nanotime() < deadline) tzr_os_yield();
    CHECK(atomic_load(&tzr_sched.npidle) > 0);
    atomic_fetch_add(&tzr_sched.nmspinning, 1);
    tsuzuri_tz_go(gc19_yield_child, NULL);
    atomic_fetch_sub(&tzr_sched.nmspinning, 1);
    tsuzuri_tz_yield();
    atomic_store(&gc19_yield_a_back, 1);
}

static void test_yield_wakes(void) {
    tzr_start();
    if (tzr_sched.nprocs < 2) {
        printf("yield wakes: skipped (P=%d)\n", tzr_sched.nprocs);
        return;
    }
    atomic_store(&gc19_yield_c_ran, 0);
    atomic_store(&gc19_yield_a_back, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(gc19_yield_parent, NULL);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&gc19_yield_c_ran) == 1 && atomic_load(&gc19_yield_a_back) == 1);
    printf("yield wakes: ok\n");
}

static _Atomic int gc19_inj_ug_ran;
static tzr_chan *gc19_inj_lg_ch;
static tzr_chan *gc19_inj_ug_ch;
static _Atomic(tzr_g *) gc19_inj_lg;
static _Atomic(tzr_g *) gc19_inj_ug;

static void gc19_inj_locked_worker(void *env) {
    (void)env;
    tsuzuri_tz_lock_thread();
    atomic_store(&gc19_inj_lg, tzr_this_m()->curg);
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(gc19_inj_lg_ch, &v, 1) == TZR_OK && v == 7);
    tsuzuri_tz_unlock_thread();
}

static void gc19_inj_unlocked_worker(void *env) {
    (void)env;
    atomic_store(&gc19_inj_ug, tzr_this_m()->curg);
    int64_t v = 0;
    CHECK(tsuzuri_tz_chan_recv(gc19_inj_ug_ch, &v, 1) == TZR_OK && v == 9);
    atomic_store(&gc19_inj_ug_ran, 1);
}

static void gc19_inj_filler(void *env) {
    (void)env;
    while (!atomic_load(&gc19_inj_go)) tzr_os_yield();
}

static void gc19_inj_driver(void *env) {
    (void)env;
    /* Wait until both target Gs are parked and all other Ps are occupied by fillers. */
    tzr_g *lg = NULL, *ug = NULL;
    while ((lg = atomic_load(&gc19_inj_lg)) == NULL || (ug = atomic_load(&gc19_inj_ug)) == NULL) tzr_os_yield();
    while (atomic_load(&lg->status) != TZR_G_WAITING || atomic_load(&ug->status) != TZR_G_WAITING) tzr_os_yield();
    while (atomic_load(&tzr_sched.npidle) != 0) tzr_os_yield();
    /* Dequeue both waiters properly, then inject together while a P turns idle. */
    tzr_lock_acquire(&gc19_inj_lg_ch->lock);
    tzr_sudog *ls = tzr_dequeue(&gc19_inj_lg_ch->recvq);
    CHECK(ls != NULL && ls->g == lg);
    *(int64_t *)ls->elem = 7;
    ls->success = 1;
    lg->param = ls;
    tzr_lock_release(&gc19_inj_lg_ch->lock);
    tzr_lock_acquire(&gc19_inj_ug_ch->lock);
    tzr_sudog *us = tzr_dequeue(&gc19_inj_ug_ch->recvq);
    CHECK(us != NULL && us->g == ug);
    *(int64_t *)us->elem = 9;
    us->success = 1;
    ug->param = us;
    tzr_lock_release(&gc19_inj_ug_ch->lock);
    tzr_g_list batch = {0};
    lg->link = ug;
    ug->link = NULL;
    batch.head = lg;
    batch.tail = ug;
    batch.count = 2;
    atomic_store(&gc19_inject_arm, 1);
    tzr_injectglist(&batch);
    atomic_store(&gc19_inj_go, 1);
    /* Hold this P until ug actually runs on the P that turned idle during TZR_INJECT_PAUSE. */
    gc19_wait_flag(&gc19_inj_ug_ran);
}

static void test_inject_locked(void) {
    tzr_start();
    if (tzr_sched.nprocs < 3) {
        printf("inject locked: skipped (P=%d)\n", tzr_sched.nprocs);
        return;
    }
    atomic_store(&gc19_inject_arm, 0);
    atomic_store(&gc19_inject_paused, 0);
    atomic_store(&gc19_inj_go, 0);
    atomic_store(&gc19_inj_ug_ran, 0);
    gc19_inj_lg = NULL;
    gc19_inj_ug = NULL;
    gc19_inj_lg_ch = chan_make(8, 0);
    gc19_inj_ug_ch = chan_make(8, 0);
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(gc19_inj_locked_worker, NULL);
    tsuzuri_tz_go(gc19_inj_unlocked_worker, NULL);
    for (int i = 0; i < tzr_sched.nprocs - 1; i++) tsuzuri_tz_go(gc19_inj_filler, NULL);
    tsuzuri_tz_go(gc19_inj_driver, NULL);
    tsuzuri_tz_boundary_leave(scope);
    CHECK(atomic_load(&gc19_inject_paused) == 1 && atomic_load(&gc19_inj_ug_ran) == 1);
    free(gc19_inj_lg_ch);
    free(gc19_inj_ug_ch);
    printf("inject locked: ok\n");
}

/* ---------------------------------------------------------------- GC20: refresh P's running record on exitsyscall fast path */

static _Atomic int gc20_g1_in;
static _Atomic int gc20_g2_in;
static _Atomic int gc20_g1_out;
static _Atomic int gc20_fillers;

static void gc20_filler(void *env) {
    (void)env;
    atomic_fetch_add(&gc20_fillers, 1);
    while (!atomic_load(&gc20_g1_out)) tzr_os_yield();
}

static void gc20_g2(void *env) {
    (void)env;
    tsuzuri_tz_blocking_enter();
    atomic_store(&gc20_g2_in, 1);
    while (!atomic_load(&gc20_g1_out)) tzr_os_yield();
    tsuzuri_tz_blocking_exit();
}

static void gc20_g1(void *env) {
    (void)env;
    while (atomic_load(&gc20_fillers) < tzr_sched.nprocs - 1) tzr_os_yield();
    tsuzuri_tz_go(gc20_g2, NULL);
    tsuzuri_tz_blocking_enter();
    atomic_store(&gc20_g1_in, 1);
    /* Spin without sleeping so G1 re-acquires the P while G2 is still in its blocking call. */
    while (!atomic_load(&gc20_g2_in)) {
    }
    tsuzuri_tz_blocking_exit();
    tzr_m *m = tzr_this_m();
    tzr_g *g = m->curg;
    uintptr_t lo = g->stack ? (uintptr_t)g->stack + g->guard_size : 0;
    CHECK(atomic_load_explicit(&m->p->runm, memory_order_relaxed) == m);
    CHECK(atomic_load_explicit(&m->p->run_lo, memory_order_relaxed) == lo);
    atomic_store(&gc20_g1_out, 1);
}

static void test_blocking_record(void) {
    tzr_start();
    for (int round = 0; round < 200; round++) {
        atomic_store(&gc20_g1_in, 0);
        atomic_store(&gc20_g2_in, 0);
        atomic_store(&gc20_g1_out, 0);
        atomic_store(&gc20_fillers, 0);
        void *scope = tsuzuri_tz_scope_enter();
        for (int i = 0; i < tzr_sched.nprocs - 1; i++) tsuzuri_tz_go(gc20_filler, NULL);
        tsuzuri_tz_go(gc20_g1, NULL);
        tsuzuri_tz_boundary_leave(scope);
    }
    printf("blocking record: ok\n");
}

static void anchor_pin_worker(void *env) {
    (void)env;
    int64_t tok = anchor_new_i64(314);
    thread_id home = this_thread();
    for (int i = 0; i < 500; i++) {
        tsuzuri_tz_yield();
        CHECK(same_thread(home, this_thread()));
        void *box = NULL;
        CHECK(tsuzuri_tz_anchor_begin(tok, &anchor_desc_i64, 0, &box) == 0);
        CHECK(*(int64_t *)box == 314);
        CHECK(tsuzuri_tz_anchor_end(tok, 0) == 1);
    }
    CHECK(tzr_this_m()->curg->lockedm != NULL);
    tsuzuri_tz_anchor_release(tok);
    CHECK(tzr_this_m()->curg->lockedm == NULL);
}

static void test_anchor_pin(void) {
    atomic_store(&anchor_live_allocs, 0);
    atomic_store(&anchor_drops, 0);
    void *scope = tsuzuri_tz_scope_enter();
    for (int i = 0; i < 4; i++) tsuzuri_tz_go(anchor_pin_worker, NULL);
    join(scope);
    CHECK(tzr_sched.nmlocked == 0);
    CHECK(atomic_load(&anchor_drops) == 4 && atomic_load(&anchor_live_allocs) == 0);
    printf("anchor pin: ok\n");
}

int main(int argc, char **argv) {
    const char *only = argc > 1 ? argv[1] : NULL;
    self_path = argv[0];
    if (only && strcmp(only, "child-deadlock") == 0) deadlock_body();
    if (only && strcmp(only, "child-deadlock-scope") == 0) deadlock_scope_body();
    if (only && strcmp(only, "child-overflow") == 0) overflow_body();
    if (only && strcmp(only, "child-small-overflow") == 0) small_overflow_body();
    if (only && strcmp(only, "child-medium-jump") == 0) medium_jump_body();
    if (only && strcmp(only, "child-exit-deadlock") == 0) exit_deadlock_body();
    if (only && strcmp(only, "child-timer-deadlock") == 0) timer_deadlock_body();
    if (only && strcmp(only, "child-recover") == 0) recover_body();
    if (only && strcmp(only, "child-report") == 0) report_body();
    if (only && strcmp(only, "child-pseudo-outside") == 0) pseudo_outside_body();
    if (only && strcmp(only, "child-anchor-shared-deadlock") == 0) anchor_shared_deadlock_body();
#if defined(TZR_ASYNC)
    if (only && strcmp(only, "child-urgent-ignored") == 0) urgent_ignored_body();
    if (only && strcmp(only, "child-urgent-forward") == 0) urgent_forward_body();
    if (only && strcmp(only, "child-urgent-window") == 0) urgent_window_body();
    if (only && strcmp(only, "child-urgent-oneshot") == 0) urgent_oneshot_body();
    if (only && strcmp(only, "child-urgent-syscall") == 0) urgent_syscall_body();
    if (only && strcmp(only, "child-urgent-paused") == 0) urgent_paused_body();
    if (only && strcmp(only, "child-urgent-nodefer") == 0) urgent_nodefer_body();
#endif
#if defined(_WIN32)
    if (only && strcmp(only, "child-hires-faults") == 0) hires_faults_body();
    if (only && strcmp(only, "child-locked-64") == 0) { locked_64_body(); return 0; }
#endif
#if !defined(_WIN32)
    if (only && strcmp(only, "child-dchan-deadlock") == 0) dchan_deadlock_body();
#endif
    if (only && strcmp(only, "child-big-select") == 0) { big_select_body(); return 0; }
    if (only && strcmp(only, "child-deep-100") == 0) { stack_body(100); return 0; }
    if (only && strcmp(only, "child-deep-900") == 0) { stack_body(900); return 0; }
    if (only && strcmp(only, "child-deep-3500") == 0) { stack_body(3500); return 0; }
    if (only && strcmp(only, "child-small-override-3500") == 0) { small_override_body(3500); return 0; }
#if defined(_WIN32)
    if (only && strcmp(only, "child-guarantee-fits") == 0) { guarantee_body(24); return 0; }
    if (only && strcmp(only, "child-guarantee-overflow") == 0) { guarantee_body(100); return 0; }
    if (only && strcmp(only, "child-small-guarantee-fits") == 0) { small_guarantee_body(40); return 0; }
    if (only && strcmp(only, "child-small-guarantee-overflow") == 0) { small_guarantee_body(200); return 0; }
#endif
#if defined(TZR_ASYNC)
    /* before the first spawn, whose sysmon installs the runtime's handler over this one */
    struct sigaction counted;
    memset(&counted, 0, sizeof counted);
    counted.sa_handler = urgent_counted;
    sigemptyset(&counted.sa_mask);
    sigaction(SIGURG, &counted, NULL);
#endif
#define RUN(name, call) if (!only || strcmp(only, name) == 0) call
    RUN("spawn", test_spawn());
    RUN("tree", test_tree());
    RUN("pingpong", test_pingpong(200000, 1));
    RUN("pingpong", test_pingpong(200000, 0));
    RUN("mpmc", test_mpmc(0));
    RUN("mpmc", test_mpmc(1));
    RUN("mpmc", test_mpmc(64));
    RUN("select", test_select());
    RUN("relay", test_relay());
    RUN("mutex", test_mutex());
    RUN("waitgroup", test_waitgroup());
    RUN("sleep", test_sleep());
    RUN("external", test_external());
    RUN("deep", test_deep());
    RUN("fp", test_fp());
    RUN("stack_size", test_stack_size());
    RUN("tiered_stacks", test_tiered_stacks());
    RUN("failures", test_failures());
    RUN("fp_mode", test_fp_mode());
    RUN("wake_many", test_wake_many());
    RUN("count_after_join", test_count_after_join());
    RUN("detector", test_detector());
    RUN("starvation", test_starvation());
    RUN("select_same", test_select_same());
    RUN("boundary", test_boundary());
    RUN("report", test_report());
    RUN("blocking", test_blocking());
    RUN("donor", test_donor());
    RUN("timer_channel", test_timer_channel());
    RUN("timer_stop", test_timer_stop());
    RUN("timer_senders", test_timer_senders());
    RUN("ticker", test_ticker());
    RUN("ticker_drop", test_ticker_drop());
    RUN("after_func", test_after_func());
    RUN("boundary_timers", test_boundary_timers());
    RUN("sleep_ms_hook", test_sleep_ms_hook());
    RUN("timer_hires", test_timer_hires());
    RUN("mutex32", test_mutex32());
    RUN("rwmutex", test_rwmutex());
    RUN("rw_writers_first", test_rw_writers_first());
    RUN("once", test_once());
    RUN("cond", test_cond());
    RUN("semaphore", test_semaphore());
    RUN("context_tree", test_context_tree());
    RUN("context_deadline", test_context_deadline());
    RUN("context_release", test_context_release());
    RUN("context_deadline_race", test_context_deadline_race());
    RUN("context_after", test_context_after());
    RUN("context_expire_boundary", test_context_expire_boundary());
    RUN("parallel", test_parallel());
    RUN("scope_run", test_scope_run());
    RUN("blocking_handoff", test_blocking_handoff());
    RUN("blocking_reacquire", test_blocking_reacquire());
    RUN("blocking_deadlock", test_blocking_deadlock());
    RUN("blocking_short_calls", test_blocking_short_calls());
    RUN("blocking_callback", test_blocking_callback());
    RUN("callback_urgent", test_callback_urgent());
    RUN("callback_release_pin", test_callback_release_pin());
    RUN("locked_thread", test_locked_thread());
    RUN("locked_guarantee", test_locked_guarantee());
    RUN("locked_yield", test_locked_yield());
#if defined(TZR_OBJC_POOLS)
    RUN("objc_pools", test_objc_pools());
#endif
    RUN("locked_yielders", test_locked_yielders());
    RUN("dchan_ring", test_dchan_ring());
    RUN("dchan_waits", test_dchan_waits());
    RUN("dchan_close", test_dchan_close());
    RUN("dchan_lock", test_dchan_lock());
    RUN("dchan_deadlock", test_dchan_deadlock());
    RUN("netpoll_pipe", test_netpoll_pipe());
    RUN("netpoll_timeout", test_netpoll_timeout());
    RUN("netpoll_close", test_netpoll_close());
    RUN("netpoll_race", test_netpoll_race());
    RUN("netpoll_et_keepalive", test_netpoll_et_keepalive());
    RUN("netpoll_shared", test_netpoll_shared());
    RUN("netpoll_batch_and_local_timers", test_netpoll_batch_and_local_timers());
    RUN("netpoll_high_concurrency_and_cancel", test_netpoll_high_concurrency_and_cancel());
    RUN("preempt_flag", test_preempt_flag());
    RUN("preempt_sysmon", test_preempt_sysmon());
    RUN("preempt_async", test_preempt_async());
    RUN("preempt_async_values", test_preempt_async_values());
    RUN("preempt_async_sve", test_preempt_async_sve());
    RUN("preempt_async_runtime", test_preempt_async_runtime());
    RUN("preempt_async_ignored", test_preempt_async_ignored());
    RUN("preempt_async_forward", test_preempt_async_forward());
    RUN("preempt_async_edges", test_preempt_async_edges());
    RUN("preempt_idle", test_preempt_idle());
    RUN("callback_scope_host_thread", test_callback_scope_host_thread());
    RUN("callback_scope_nested", test_callback_scope_nested());
    RUN("pseudo_outside_detector", test_pseudo_outside_detector());
    RUN("pseudo_without_entry", test_pseudo_without_entry());
    RUN("pseudo_reenters_runtime", test_pseudo_reenters_runtime());
    RUN("anchor_tokens", test_anchor_tokens());
    RUN("anchor_nested", test_anchor_nested());
    RUN("anchor_dying", test_anchor_dying());
    RUN("anchor_reset_epoch", test_anchor_reset_epoch());
    RUN("anchor_generation_retire", test_anchor_generation_retire());
    RUN("anchor_threads", test_anchor_threads());
    RUN("anchor_pin", test_anchor_pin());
    RUN("anchor_shared", test_anchor_shared());
    RUN("anchor_shared_deadlock", test_anchor_shared_deadlock());
    RUN("blocking_handoff_ring", test_blocking_handoff_ring());
    RUN("yield_wakes", test_yield_wakes());
    RUN("inject_locked", test_inject_locked());
    RUN("blocking_record", test_blocking_record());
    RUN("long_sleep", test_long_sleep()); /* last: its sleeper never ends */
    printf("all passed\n");
    return 0;
}
