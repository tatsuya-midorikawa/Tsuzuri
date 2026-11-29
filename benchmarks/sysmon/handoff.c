/* Benchmarks of Windows sysmon periodic wait and blocking P handoff (W34).
 * Included runtime directory is chosen by `-I <runtime_dir>` so before/after
 * runtimes can be compared with the exact same harness binary flags. */
#undef NDEBUG
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#elif defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include "tzroutine.c"

#include <assert.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#if !defined(_WIN32)
#include <sys/resource.h>
#include <time.h>
#endif

static double process_cpu_ms(void) {
#if defined(_WIN32)
    FILETIME creation, exit_time, kernel, user;
    assert(GetProcessTimes(GetCurrentProcess(), &creation, &exit_time, &kernel, &user) != 0);
    uint64_t k = ((uint64_t)kernel.dwHighDateTime << 32) | kernel.dwLowDateTime;
    uint64_t u = ((uint64_t)user.dwHighDateTime << 32) | user.dwLowDateTime;
    return (double)(k + u) / 10000.0;
#else
    struct rusage usage;
    assert(getrusage(RUSAGE_SELF, &usage) == 0);
    return (usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * 1000.0
        + (usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) / 1000.0;
#endif
}

static void os_sleep_ms(int ms) {
#if defined(_WIN32)
    Sleep((DWORD)ms);
#else
    struct timespec req = { ms / 1000, (long)(ms % 1000) * 1000000L };
    while (nanosleep(&req, &req) == -1 && errno == EINTR) {}
#endif
}

static int current_hires(void) {
#if defined(_WIN32) && defined(TZR_HAS_SYSMON_HIRES)
    return atomic_load_explicit(&tzr_sysmon_hires, memory_order_relaxed);
#elif defined(_WIN32)
    return 0;
#else
    return -1;
#endif
}

static int ascending_double(const void *left, const void *right) {
    double a = *(const double *)left;
    double b = *(const double *)right;
    return (a > b) - (a < b);
}

static void noop_task(void *env) { (void)env; }

static _Atomic int64_t spinner_rounds;
static _Atomic int64_t first_run_ns;
static _Atomic int call_active;
static _Atomic int spinner_stop;

typedef struct {
    int64_t duration_ns;
    int calls;
    int progressed;
    int64_t total_steps;
    double *latencies;
    int lat_count;
} handoff_args;

static void handoff_spinner(void *env) {
    (void)env;
    while (!atomic_load_explicit(&spinner_stop, memory_order_acquire)) {
        if (atomic_load_explicit(&call_active, memory_order_acquire)
            && atomic_load_explicit(&first_run_ns, memory_order_relaxed) == 0) {
            int64_t expected = 0;
            int64_t now = tzr_nanotime();
            (void)atomic_compare_exchange_strong_explicit(
                &first_run_ns, &expected, now, memory_order_acq_rel, memory_order_relaxed);
        }
        atomic_fetch_add_explicit(&spinner_rounds, 1, memory_order_acq_rel);
        tsuzuri_tz_yield();
    }
}

static void handoff_caller(void *env) {
    handoff_args *args = env;
    tsuzuri_tz_yield();
    for (int i = 0; i < args->calls; i++) {
        int64_t before = atomic_load_explicit(&spinner_rounds, memory_order_acquire);
        atomic_store_explicit(&first_run_ns, 0, memory_order_relaxed);
        int64_t start = tzr_nanotime();
        atomic_store_explicit(&call_active, 1, memory_order_release);
        tsuzuri_tz_blocking_enter();
        int64_t deadline = start + args->duration_ns;
        while (tzr_nanotime() < deadline) {}
        /* Close the active window and snapshot progress before blocking_exit, which may wait
         * to reacquire P while the spinner runs after the blocking body has already finished. */
        atomic_store_explicit(&call_active, 0, memory_order_seq_cst);
        int64_t during = atomic_load_explicit(&spinner_rounds, memory_order_acquire);
        int64_t first = atomic_load_explicit(&first_run_ns, memory_order_acquire);
        tsuzuri_tz_blocking_exit();
        int64_t delta = during - before;
        if (delta > 0) {
            args->progressed++;
            args->total_steps += delta;
            double lat = first > start ? (double)(first - start) / 1000000.0 : 0.0;
            args->latencies[args->lat_count++] = lat;
        }
        tsuzuri_tz_yield();
    }
    atomic_store_explicit(&spinner_stop, 1, memory_order_release);
}

static int run_handoff(int duration_ms, int calls) {
    assert(duration_ms > 0 && calls > 0 && calls <= 10000);
    /* Warm up the scheduler and sysmon thread before timing. */
    void *warm = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(noop_task, NULL);
    assert(tsuzuri_tz_scope_leave(warm) == 0);
    assert(tzr_sched.nprocs == 1);
    os_sleep_ms(20);

    double *latencies = calloc((size_t)calls, sizeof *latencies);
    assert(latencies != NULL);
    handoff_args args = {
        .duration_ns = (int64_t)duration_ms * 1000000,
        .calls = calls,
        .progressed = 0,
        .total_steps = 0,
        .latencies = latencies,
        .lat_count = 0,
    };
    atomic_store(&spinner_rounds, 0);
    atomic_store(&first_run_ns, 0);
    atomic_store(&call_active, 0);
    atomic_store(&spinner_stop, 0);

    double cpu0 = process_cpu_ms();
    int64_t wall0 = tzr_nanotime();
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(handoff_spinner, NULL);
    tsuzuri_tz_go(handoff_caller, &args);
    assert(tsuzuri_tz_scope_leave(scope) == 0);
    double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
    double cpu_ms = process_cpu_ms() - cpu0;
    if (cpu_ms < 0.0) cpu_ms = 0.0;

    double p50 = -1.0, p99 = -1.0, max_lat = -1.0;
    if (args.lat_count > 0) {
        qsort(latencies, (size_t)args.lat_count, sizeof *latencies, ascending_double);
        p50 = latencies[args.lat_count / 2];
        int idx99 = (args.lat_count * 99) / 100;
        if (idx99 >= args.lat_count) idx99 = args.lat_count - 1;
        p99 = latencies[idx99];
        max_lat = latencies[args.lat_count - 1];
    }
    free(latencies);
    printf("{\"mode\":\"handoff\",\"duration_ms\":%d,\"calls\":%d,\"progressed\":%d,"
           "\"steps\":%" PRId64 ",\"lat_p50_ms\":%.4f,\"lat_p99_ms\":%.4f,\"lat_max_ms\":%.4f,"
           "\"wall_ms\":%.4f,\"cpu_ms\":%.4f,\"hires\":%d}\n",
           duration_ms, calls, args.progressed, args.total_steps,
           p50, p99, max_lat, wall_ms, cpu_ms, current_hires());
    return 0;
}

/* Measures sysmon's own CPU consumption without worker busy-spin noise:
 * 4 cycles x (40 ms passive blocking call that triggers a retake and resets sysmon's delay to
 * TZR_SYSMON_MIN, followed by 200 ms passive P-held sleep during which sysmon runs all 50 fast
 * rounds and backs off to TZR_SYSMON_MAX). */
static void cpu_holder(void *env) {
    int cycles = *(int *)env;
    for (int i = 0; i < cycles; i++) {
        /* Passive blocking call >= 40 ms: sysmon retakes P 0, parks when P 0 becomes idle,
         * and wakes via tzr_sysmon_kick with delay = TZR_SYSMON_MIN when this call exits. */
        tsuzuri_tz_blocking_enter();
        os_sleep_ms(40);
        tsuzuri_tz_blocking_exit();
        /* Hold P 0 in TZR_P_RUNNING while passively sleeping 200 ms: worker uses ~0 CPU while
         * sysmon runs its 50 x TZR_SYSMON_MIN rounds and backs off to TZR_SYSMON_MAX. */
        os_sleep_ms(200);
    }
}

static int run_sysmon_cpu(int cycles) {
    assert(cycles > 0 && cycles <= 100);
    void *warm = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(noop_task, NULL);
    assert(tsuzuri_tz_scope_leave(warm) == 0);
    assert(tzr_sched.nprocs == 1);
    os_sleep_ms(20);

    double cpu0 = process_cpu_ms();
    int64_t wall0 = tzr_nanotime();
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(cpu_holder, &cycles);
    assert(tsuzuri_tz_scope_leave(scope) == 0);
    double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
    double cpu_ms = process_cpu_ms() - cpu0;
    if (cpu_ms < 0.0) cpu_ms = 0.0;
    printf("{\"mode\":\"sysmon-cpu\",\"cycles\":%d,\"wall_ms\":%.4f,\"cpu_ms\":%.4f,\"hires\":%d}\n",
           cycles, wall_ms, cpu_ms, current_hires());
    return 0;
}

static int parse_positive_int(const char *text, int max_value) {
    errno = 0;
    char *end = NULL;
    long value = strtol(text, &end, 10);
    if (errno != 0 || end == text || *end != '\0' || value <= 0 || value > max_value) {
        fprintf(stderr, "invalid positive integer argument: %s\n", text);
        exit(2);
    }
    return (int)value;
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "cpu") == 0) {
        return run_sysmon_cpu(parse_positive_int(argv[2], 100));
    }
    if (argc == 3) {
        return run_handoff(parse_positive_int(argv[1], 60000), parse_positive_int(argv[2], 10000));
    }
    fprintf(stderr, "usage: handoff <duration_ms> <calls> | handoff cpu <cycles>\n");
    return 2;
}
