/* W29: C host helper linked into `benchmarks/callbacks/Main.tz`.
 * Drives generated `@tz.callback.*` wrappers across `main`, `locked-fast`, `locked-idle`, `locked-busy`,
 * and (on Windows) `modal` (`RegisterClassExW` + `GetMessageW` + `PostMessageW`), recording monotonic
 * entry latencies and emitting a single JSON summary line. */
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
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef UNICODE
#define UNICODE
#endif
#include <windows.h>
#else
#include <time.h>
#endif

typedef int64_t (*w29_cb_fn)(int64_t);

static int64_t w29_now_ns(void) {
#if defined(_WIN32)
    static LARGE_INTEGER freq;
    if (freq.QuadPart == 0) QueryPerformanceFrequency(&freq);
    LARGE_INTEGER c;
    QueryPerformanceCounter(&c);
    uint64_t q = (uint64_t)c.QuadPart / (uint64_t)freq.QuadPart;
    uint64_t r = (uint64_t)c.QuadPart % (uint64_t)freq.QuadPart;
    return (int64_t)(q * 1000000000ULL + r * 1000000000ULL / (uint64_t)freq.QuadPart);
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + ts.tv_nsec;
#endif
}

static void w29_busy_wait_ns(int64_t ns) {
    int64_t end = w29_now_ns() + ns;
    while (w29_now_ns() < end) {
#if defined(_WIN32)
        YieldProcessor();
#endif
    }
}

static int w29_cmp_i64(const void *a, const void *b) {
    int64_t x = *(const int64_t *)a;
    int64_t y = *(const int64_t *)b;
    return (x > y) - (x < y);
}

static double w29_pct_ms(int64_t *sorted, int count, int num, int den) {
    if (count <= 0) return -1.0;
    int rank = ((int)((int64_t)count * num + den - 1) / den) - 1;
    if (rank < 0) rank = 0;
    if (rank >= count) rank = count - 1;
    return (double)sorted[rank] / 1e6;
}

static int64_t *g_latencies = NULL;
static int g_cap = 0;
static int g_recorded = 0;
static _Atomic int g_worker_ready = 0;
static _Atomic int g_go = 0;
static _Atomic int64_t g_call_start_ns = 0;
static _Atomic int64_t g_invoked = 0;
static int64_t g_t0_ns = 0;

void w29_begin(int32_t cap) {
    free(g_latencies);
    g_cap = (int)cap;
    g_recorded = 0;
    atomic_store(&g_worker_ready, 0);
    atomic_store(&g_go, 0);
    g_latencies = g_cap > 0 ? (int64_t *)calloc((size_t)g_cap, sizeof(int64_t)) : NULL;
    atomic_store(&g_invoked, 0);
    g_t0_ns = w29_now_ns();
}

void w29_wait_go(void) {
    atomic_store_explicit(&g_worker_ready, 1, memory_order_release);
    while (!atomic_load_explicit(&g_go, memory_order_acquire)) {
        w29_busy_wait_ns(50000LL);
    }
}

int32_t w29_is_worker_ready(void) {
    return (int32_t)atomic_load_explicit(&g_worker_ready, memory_order_acquire);
}

void w29_signal_go(void) {
    g_t0_ns = w29_now_ns();
    atomic_store_explicit(&g_go, 1, memory_order_release);
}

int64_t w29_mark_entry(int32_t record_latency) {
    int64_t now = w29_now_ns();
    if (record_latency && g_latencies != NULL && g_recorded < g_cap) {
        int64_t sent = atomic_load_explicit(&g_call_start_ns, memory_order_acquire);
        g_latencies[g_recorded++] = now - sent;
    }
    return atomic_fetch_add_explicit(&g_invoked, 1, memory_order_relaxed) + 1;
}

int64_t w29_run_fast(int32_t calls, w29_cb_fn cb) {
    int64_t last = 0;
    for (int32_t i = 0; i < calls; ++i) {
        last = cb(0);
    }
    return last;
}

int64_t w29_run_after_wait(int64_t wait_ns, w29_cb_fn cb) {
    w29_busy_wait_ns(wait_ns);
    atomic_store_explicit(&g_call_start_ns, w29_now_ns(), memory_order_release);
    return cb(1);
}

#if defined(_WIN32)
static w29_cb_fn g_modal_cb = NULL;
static int g_modal_target = 0;
static HANDLE g_modal_ack = NULL;

static LRESULT CALLBACK w29_tz_modal_wndproc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_APP) {
        int64_t n = g_modal_cb(1);
        SetEvent(g_modal_ack);
        if (n >= g_modal_target) DestroyWindow(hwnd);
        return 0;
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

typedef struct {
    HWND hwnd;
    int calls;
    int64_t interval_ns;
} w29_poster_arg;

static DWORD WINAPI w29_poster_proc(LPVOID param) {
    w29_poster_arg *p = param;
    while (!atomic_load_explicit(&g_go, memory_order_acquire)) {
        w29_busy_wait_ns(50000LL);
    }
    for (int i = 0; i < p->calls; ++i) {
        w29_busy_wait_ns(p->interval_ns);
        atomic_store_explicit(&g_call_start_ns, w29_now_ns(), memory_order_release);
        PostMessageW(p->hwnd, WM_APP, (WPARAM)i, 0);
        WaitForSingleObject(g_modal_ack, 5000);
    }
    return 0;
}

int64_t w29_run_modal(int32_t calls, int64_t interval_ns, w29_cb_fn cb) {
    WNDCLASSEXW wc;
    ZeroMemory(&wc, sizeof wc);
    wc.cbSize = sizeof wc;
    wc.lpfnWndProc = w29_tz_modal_wndproc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"tz-w29-modal-tz";
    RegisterClassExW(&wc);
    HWND hwnd = CreateWindowExW(0, L"tz-w29-modal-tz", L"w29", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, wc.hInstance, NULL);
    if (!hwnd) return -1;
    g_modal_cb = cb;
    g_modal_target = (int)calls;
    g_modal_ack = CreateEventW(NULL, FALSE, FALSE, NULL);

    w29_poster_arg arg = { hwnd, (int)calls, interval_ns };
    HANDLE th = CreateThread(NULL, 0, w29_poster_proc, &arg, 0, NULL);
    atomic_store_explicit(&g_worker_ready, 1, memory_order_release);
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    WaitForSingleObject(th, 5000);
    CloseHandle(th);
    CloseHandle(g_modal_ack);
    g_modal_ack = NULL;
    return atomic_load(&g_invoked);
}
#else
int64_t w29_run_modal(int32_t calls, int64_t interval_ns, w29_cb_fn cb) {
    (void)calls;
    (void)interval_ns;
    (void)cb;
    return -1;
}
#endif

int64_t w29_finish(int32_t mode_id, int32_t calls) {
    int64_t wall_ns = w29_now_ns() - g_t0_ns;
    int64_t invoked = atomic_load(&g_invoked);
    const char *mode = mode_id == 0 ? "main"
        : mode_id == 1 ? "locked-fast"
        : mode_id == 2 ? "locked-idle"
        : mode_id == 3 ? "locked-busy"
        : "modal";
    double p50 = -1.0, p99 = -1.0, lmax = -1.0;
    if (g_recorded > 0 && g_latencies != NULL) {
        qsort(g_latencies, (size_t)g_recorded, sizeof(int64_t), w29_cmp_i64);
        p50 = w29_pct_ms(g_latencies, g_recorded, 50, 100);
        p99 = w29_pct_ms(g_latencies, g_recorded, 99, 100);
        lmax = (double)g_latencies[g_recorded - 1] / 1e6;
    }
    printf("{\"lang\":\"tsuzuri\",\"mode\":\"%s\",\"calls\":%d,\"invoked\":%" PRId64
           ",\"wall_ms\":%.4f,\"lat_p50_ms\":%.4f,\"lat_p99_ms\":%.4f,\"lat_max_ms\":%.4f"
           ",\"fast\":-1,\"idle\":-1,\"wait\":-1,\"wait_ms\":-1,\"hires\":-1}\n",
           mode, (int)calls, invoked, (double)wall_ns / 1e6, p50, p99, lmax);
    free(g_latencies);
    g_latencies = NULL;
    return invoked;
}

void w29_pause_us(int32_t us) {
    w29_busy_wait_ns((int64_t)us * 1000LL);
}
