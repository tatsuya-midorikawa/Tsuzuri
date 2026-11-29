/* W29: C callback P-reclaim latency benchmark (`src/runtime/tzroutine.c` included directly).
 * Measures configurations:
 *   1  `main`        : pseudo-G on the main thread invoking a static callback N times.
 *   2a `locked-fast` : locked G (`tsuzuri_tz_lock_thread`) invoking a callback N times without blocking wait.
 *   2b `locked-idle` : locked G waiting 12 ms so sysmon retakes its P while another P stays idle.
 *   3  `locked-busy` : locked G waiting 3 ms while compute Gs (with preemption checks) saturate all Ps.
 *   3w `modal`       : (Windows) locked G pumping `GetMessageW` while a host thread posts `WM_APP` every 4 ms
 *                      and compute Gs saturate all Ps; measures `PostMessageW` -> WndProc body latency. */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#undef NDEBUG
#include <assert.h>
#include <inttypes.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define TZR_CALLBACK_STATS 1
#include "tzroutine.c"

static int cmp_i64(const void *a, const void *b) {
    int64_t x = *(const int64_t *)a;
    int64_t y = *(const int64_t *)b;
    return (x > y) - (x < y);
}

static double pct_ms(int64_t *sorted, int count, int num, int den) {
    if (count <= 0) return -1.0;
    int rank = ((int)((int64_t)count * num + den - 1) / den) - 1;
    if (rank < 0) rank = 0;
    if (rank >= count) rank = count - 1;
    return (double)sorted[rank] / 1e6;
}

static void busy_sleep_ns(int64_t ns) {
    int64_t deadline = tzr_nanotime() + ns;
    while (tzr_nanotime() < deadline) {
#if defined(_WIN32)
        YieldProcessor();
#endif
    }
}

static _Atomic int stop_spinners;
static _Atomic int spinners_started;
static _Atomic uint64_t spinner_sink;

static void compute_spinner(void *arg) {
    (void)arg;
    atomic_fetch_add_explicit(&spinners_started, 1, memory_order_release);
    uint64_t x = 0x123456789abcdef0ULL;
    while (!atomic_load_explicit(&stop_spinners, memory_order_relaxed)) {
        for (int i = 0; i < 64; ++i) {
            x = x * 6364136223846793005ULL + 1442695040888963407ULL;
        }
        if (atomic_load_explicit(&tsuzuri_tz_preempt_pending, memory_order_relaxed) != 0) {
            tsuzuri_tz_preempt_check(&tsuzuri_tz_preempt_pending);
        }
    }
    atomic_fetch_xor_explicit(&spinner_sink, x, memory_order_relaxed);
}

typedef struct {
    int calls;
    int expected_spinners;
    int64_t wait_ns;
    int64_t *latencies;
    _Atomic int64_t invoked;
    _Atomic int pinned;
    _Atomic int go;
} cb_bench_ctx;

static void invoke_simulated_callback(cb_bench_ctx *ctx, int record_index) {
    int64_t t0 = record_index >= 0 ? tzr_nanotime() : 0;
    int32_t depth = tsuzuri_tz_callback_enter();
    void *scope = tsuzuri_tz_callback_scope_enter();
    if (record_index >= 0) {
        ctx->latencies[record_index] = tzr_nanotime() - t0;
    }
    atomic_fetch_add_explicit(&ctx->invoked, 1, memory_order_relaxed);
    tsuzuri_tz_callback_scope_leave(scope);
    tsuzuri_tz_callback_exit(depth);
}

static void locked_fast_worker(void *arg) {
    cb_bench_ctx *ctx = arg;
    tsuzuri_tz_lock_thread();
    tsuzuri_tz_blocking_enter();
    for (int i = 0; i < ctx->calls; ++i) {
        invoke_simulated_callback(ctx, -1);
    }
    tsuzuri_tz_blocking_exit();
    tsuzuri_tz_unlock_thread();
}

static void locked_wait_worker(void *arg) {
    cb_bench_ctx *ctx = arg;
    tsuzuri_tz_lock_thread();
    atomic_store_explicit(&ctx->pinned, 1, memory_order_release);
    if (ctx->expected_spinners > 0) {
        tsuzuri_tz_blocking_enter();
        while (!atomic_load_explicit(&ctx->go, memory_order_acquire)) {
            tzr_os_yield();
        }
        tsuzuri_tz_blocking_exit();
    }
    for (int i = 0; i < ctx->calls; ++i) {
        tsuzuri_tz_blocking_enter();
        busy_sleep_ns(ctx->wait_ns);
        invoke_simulated_callback(ctx, i);
        tsuzuri_tz_blocking_exit();
    }
    tsuzuri_tz_unlock_thread();
}

#if defined(_WIN32)
typedef struct {
    HWND hwnd;
    int calls;
    int64_t interval_ns;
    _Atomic int *go;
    _Atomic int64_t post_ns;
    HANDLE ack;
} modal_poster_ctx;

static cb_bench_ctx *g_modal_ctx = NULL;
static modal_poster_ctx *g_modal_poster = NULL;
static int g_modal_index = 0;

static LRESULT CALLBACK modal_wndproc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_APP) {
        int32_t depth = tsuzuri_tz_callback_enter();
        void *scope = tsuzuri_tz_callback_scope_enter();
        int64_t now = tzr_nanotime();
        int64_t sent = atomic_load_explicit(&g_modal_poster->post_ns, memory_order_acquire);
        int idx = g_modal_index++;
        if (idx < g_modal_ctx->calls) {
            g_modal_ctx->latencies[idx] = now - sent;
        }
        atomic_fetch_add_explicit(&g_modal_ctx->invoked, 1, memory_order_relaxed);
        SetEvent(g_modal_poster->ack);
        if (idx + 1 >= g_modal_ctx->calls) {
            DestroyWindow(hwnd);
        }
        tsuzuri_tz_callback_scope_leave(scope);
        tsuzuri_tz_callback_exit(depth);
        return 0;
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static DWORD WINAPI modal_poster_thread(LPVOID param) {
    modal_poster_ctx *p = param;
    while (!atomic_load_explicit(p->go, memory_order_acquire)) {
        tzr_os_yield();
    }
    for (int i = 0; i < p->calls; ++i) {
        busy_sleep_ns(p->interval_ns);
        atomic_store_explicit(&p->post_ns, tzr_nanotime(), memory_order_release);
        PostMessageW(p->hwnd, WM_APP, (WPARAM)i, 0);
        WaitForSingleObject(p->ack, 5000);
    }
    return 0;
}

static void locked_modal_worker(void *arg) {
    cb_bench_ctx *ctx = arg;
    tsuzuri_tz_lock_thread();
    WNDCLASSEXW wc;
    ZeroMemory(&wc, sizeof wc);
    wc.cbSize = sizeof wc;
    wc.lpfnWndProc = modal_wndproc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"tz-w29-modal-c";
    RegisterClassExW(&wc);
    HWND hwnd = CreateWindowExW(0, L"tz-w29-modal-c", L"w29", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, wc.hInstance, NULL);
    assert(hwnd != NULL);

    modal_poster_ctx poster;
    poster.hwnd = hwnd;
    poster.calls = ctx->calls;
    poster.interval_ns = ctx->wait_ns;
    poster.go = &ctx->go;
    atomic_init(&poster.post_ns, 0);
    poster.ack = CreateEventW(NULL, FALSE, FALSE, NULL);
    assert(poster.ack != NULL);

    g_modal_ctx = ctx;
    g_modal_poster = &poster;
    g_modal_index = 0;

    HANDLE poster_thread = CreateThread(NULL, 0, modal_poster_thread, &poster, 0, NULL);
    assert(poster_thread != NULL);

    /* Inside a single blocking host modal call (matching `MessageBoxW` / `DialogBoxW` / `w29_run_modal`),
     * each `WM_APP` enters Tsuzuri through `tsuzuri_tz_callback_enter()`. */
    tsuzuri_tz_blocking_enter();
    atomic_store_explicit(&ctx->pinned, 1, memory_order_release);
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    tsuzuri_tz_blocking_exit();

    WaitForSingleObject(poster_thread, 5000);
    CloseHandle(poster_thread);
    CloseHandle(poster.ack);
    tsuzuri_tz_unlock_thread();
}
#endif

static void reset_cb_stats(void) {
#if defined(TZR_CALLBACK_STATS_AVAILABLE)
    atomic_store(&tzr_cb_stats.fast, 0);
    atomic_store(&tzr_cb_stats.idle, 0);
    atomic_store(&tzr_cb_stats.wait, 0);
    atomic_store(&tzr_cb_stats.wait_ns, 0);
#endif
}

static void read_cb_stats(int64_t *fast, int64_t *idle, int64_t *wait, double *wait_ms) {
#if defined(TZR_CALLBACK_STATS_AVAILABLE)
    *fast = atomic_load(&tzr_cb_stats.fast);
    *idle = atomic_load(&tzr_cb_stats.idle);
    *wait = atomic_load(&tzr_cb_stats.wait);
    *wait_ms = (double)atomic_load(&tzr_cb_stats.wait_ns) / 1e6;
#else
    *fast = -1;
    *idle = -1;
    *wait = -1;
    *wait_ms = -1.0;
#endif
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: latency <main|locked-fast|locked-idle|locked-busy|modal> <calls>\n");
        return 2;
    }
    const char *mode = argv[1];
    int calls = atoi(argv[2]);
    assert(calls > 0);

    cb_bench_ctx ctx;
    ctx.calls = calls;
    ctx.expected_spinners = 0;
    ctx.wait_ns = 0;
    ctx.latencies = calloc((size_t)calls, sizeof(int64_t));
    assert(ctx.latencies != NULL);
    atomic_init(&ctx.invoked, 0);
    atomic_init(&ctx.pinned, 0);
    atomic_init(&ctx.go, 0);

    /* Ensure scheduler & sysmon are started before timed region for locked workloads. */
    if (strcmp(mode, "main") != 0) {
        void *warm = tsuzuri_tz_scope_enter();
        atomic_store(&stop_spinners, 1);
        tsuzuri_tz_go(compute_spinner, NULL);
        tsuzuri_tz_scope_leave(warm);
    }

    reset_cb_stats();
    int has_latencies = 0;
    int64_t t_start = tzr_nanotime();

    if (strcmp(mode, "main") == 0) {
        for (int i = 0; i < calls; ++i) {
            invoke_simulated_callback(&ctx, -1);
        }
    } else if (strcmp(mode, "locked-fast") == 0) {
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(locked_fast_worker, &ctx);
        tsuzuri_tz_scope_leave(scope);
    } else if (strcmp(mode, "locked-idle") == 0) {
        has_latencies = 1;
        ctx.wait_ns = 12 * 1000 * 1000LL; /* > TZR_SYSCALL_LONG (10 ms) so sysmon retakes P */
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(locked_wait_worker, &ctx);
        tsuzuri_tz_scope_leave(scope);
    } else if (strcmp(mode, "locked-busy") == 0) {
        has_latencies = 1;
        ctx.wait_ns = 3 * 1000 * 1000LL;
        int nspin = tzr_sched.nprocs;
        ctx.expected_spinners = nspin;
        atomic_store(&stop_spinners, 0);
        atomic_store(&spinners_started, 0);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(locked_wait_worker, &ctx);
        while (!atomic_load_explicit(&ctx.pinned, memory_order_acquire)) {
            tsuzuri_tz_yield();
        }
        for (int s = 0; s < nspin; ++s) {
            tsuzuri_tz_go(compute_spinner, NULL);
        }
        tsuzuri_tz_blocking_enter();
        while (atomic_load_explicit(&spinners_started, memory_order_acquire) < nspin) {
            tzr_os_yield();
        }
        reset_cb_stats();
        t_start = tzr_nanotime();
        atomic_store_explicit(&ctx.go, 1, memory_order_release);
        while (atomic_load_explicit(&ctx.invoked, memory_order_acquire) < calls) {
            busy_sleep_ns(200 * 1000LL);
        }
        atomic_store_explicit(&stop_spinners, 1, memory_order_release);
        tsuzuri_tz_blocking_exit();
        tsuzuri_tz_scope_leave(scope);
    }
#if defined(_WIN32)
    else if (strcmp(mode, "modal") == 0) {
        has_latencies = 1;
        ctx.wait_ns = 4 * 1000 * 1000LL;
        int nspin = tzr_sched.nprocs;
        ctx.expected_spinners = nspin;
        atomic_store(&stop_spinners, 0);
        atomic_store(&spinners_started, 0);
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(locked_modal_worker, &ctx);
        while (!atomic_load_explicit(&ctx.pinned, memory_order_acquire)) {
            tsuzuri_tz_yield();
        }
        for (int s = 0; s < nspin; ++s) {
            tsuzuri_tz_go(compute_spinner, NULL);
        }
        tsuzuri_tz_blocking_enter();
        while (atomic_load_explicit(&spinners_started, memory_order_acquire) < nspin) {
            tzr_os_yield();
        }
        reset_cb_stats();
        t_start = tzr_nanotime();
        atomic_store_explicit(&ctx.go, 1, memory_order_release);
        while (atomic_load_explicit(&ctx.invoked, memory_order_acquire) < calls) {
            busy_sleep_ns(200 * 1000LL);
        }
        atomic_store_explicit(&stop_spinners, 1, memory_order_release);
        tsuzuri_tz_blocking_exit();
        tsuzuri_tz_scope_leave(scope);
    }
#endif
    else {
        fprintf(stderr, "unknown mode: %s\n", mode);
        free(ctx.latencies);
        return 2;
    }

    int64_t wall_ns = tzr_nanotime() - t_start;
    int64_t invoked = atomic_load(&ctx.invoked);
    assert(invoked == calls);

    double p50 = -1.0, p99 = -1.0, lmax = -1.0;
    if (has_latencies) {
        qsort(ctx.latencies, (size_t)calls, sizeof(int64_t), cmp_i64);
        p50 = pct_ms(ctx.latencies, calls, 50, 100);
        p99 = pct_ms(ctx.latencies, calls, 99, 100);
        lmax = (double)ctx.latencies[calls - 1] / 1e6;
    }
    int64_t s_fast = -1, s_idle = -1, s_wait = -1;
    double s_wait_ms = -1.0;
    read_cb_stats(&s_fast, &s_idle, &s_wait, &s_wait_ms);
    int hires = -1;
#if defined(_WIN32)
    hires = atomic_load(&tzr_sysmon_hires);
#endif

    printf("{\"lang\":\"c\",\"mode\":\"%s\",\"calls\":%d,\"invoked\":%" PRId64
           ",\"wall_ms\":%.4f,\"lat_p50_ms\":%.4f,\"lat_p99_ms\":%.4f,\"lat_max_ms\":%.4f"
           ",\"fast\":%" PRId64 ",\"idle\":%" PRId64 ",\"wait\":%" PRId64 ",\"wait_ms\":%.4f,\"hires\":%d}\n",
           mode, calls, invoked, (double)wall_ns / 1e6, p50, p99, lmax,
           s_fast, s_idle, s_wait, s_wait_ms, hires);
    free(ctx.latencies);
    return 0;
}
