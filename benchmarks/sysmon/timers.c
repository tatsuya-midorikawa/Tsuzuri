/* Benchmarks of Windows timer thread wait resolution (W41):
 * main-thread and tzroutine tsuzuri_tz_sleep (100 us..20 ms), one-shot SEND timers
 * (Time.after: 1, 5, 20 ms), periodic TICK timers (Ticker: 1, 5, 20 ms), and process
 * CPU time while receiving a 1 ms Ticker for 2 seconds. */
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

static int current_timer_hires(void) {
#if defined(_WIN32) && defined(TZR_HAS_HIRES)
    return atomic_load_explicit(&tzr_timer_wait.hires, memory_order_relaxed);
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

static tzr_chan *alloc_timer_chan(void) {
    tzr_chan *c = calloc(1, sizeof(tzr_chan) + sizeof(int64_t));
    assert(c != NULL);
    tsuzuri_tz_chan_init(c, 8, 1);
    return c;
}

static void free_timer_chan(void *p) {
    free(p);
}

static void drop_timer_chan(tzr_chan *c) {
    tzr_timer_unref(c, free_timer_chan);
}

static void emit_stats(const char *workload, const double *samples, int count, int early,
                       double wall_ms, double cpu_ms) {
    double *sorted = calloc((size_t)count, sizeof *sorted);
    assert(sorted != NULL);
    double sum = 0.0;
    for (int i = 0; i < count; i++) {
        sorted[i] = samples[i];
        sum += samples[i];
    }
    qsort(sorted, (size_t)count, sizeof *sorted, ascending_double);
    double mean_ms = sum / (double)count;
    double p50_ms = sorted[count / 2];
    double min_ms = sorted[0];
    double max_ms = sorted[count - 1];
    free(sorted);
    printf("{\"workload\":\"%s\",\"count\":%d,\"mean_ms\":%.4f,\"p50_ms\":%.4f,"
           "\"min_ms\":%.4f,\"max_ms\":%.4f,\"early\":%d,\"wall_ms\":%.4f,"
           "\"cpu_ms\":%.4f,\"hires\":%d}\n",
           workload, count, mean_ms, p50_ms, min_ms, max_ms, early,
           wall_ms, cpu_ms < 0.0 ? 0.0 : cpu_ms, current_timer_hires());
}

typedef struct {
    int64_t ns;
    int reps;
    double *samples;
    int early;
} sleep_g_args;

static void sleep_g_worker(void *env) {
    sleep_g_args *args = env;
    for (int i = 0; i < args->reps; i++) {
        int64_t t0 = tzr_nanotime();
        assert(tsuzuri_tz_sleep(args->ns) == 0);
        int64_t dt = tzr_nanotime() - t0;
        if (dt < args->ns) args->early++;
        args->samples[i] = (double)dt / 1000000.0;
    }
}

typedef struct {
    int64_t ns;
    int reps;
    double *samples;
    int early;
} after_g_args;

static void after_g_worker(void *env) {
    after_g_args *args = env;
    for (int i = 0; i < args->reps; i++) {
        tzr_chan *c = alloc_timer_chan();
        int64_t t0 = tzr_nanotime();
        (void)tsuzuri_tz_timer_new(c, free_timer_chan, args->ns, 0, TZR_TIMER_SEND, 0, NULL, NULL, NULL);
        int64_t sent = 0;
        assert(tsuzuri_tz_chan_recv(c, &sent, 1) == TZR_OK);
        int64_t t1 = tzr_nanotime();
        drop_timer_chan(c);
        if (sent < t0 + args->ns || t1 < t0 + args->ns) args->early++;
        args->samples[i] = (double)(t1 - t0) / 1000000.0;
    }
}

typedef struct {
    int64_t ns;
    int reps;
    double *samples;
    int early;
} ticker_g_args;

static void ticker_g_worker(void *env) {
    ticker_g_args *args = env;
    tzr_chan *block = alloc_timer_chan();
    int64_t t0 = tzr_nanotime();
    void *t = tsuzuri_tz_timer_new(block, free_timer_chan, args->ns, args->ns, TZR_TIMER_TICK, 1,
                                   NULL, NULL, NULL);
    tzr_chan *c = tsuzuri_tz_timer_chan(t);
    int64_t prev = t0;
    for (int i = 0; i < args->reps; i++) {
        int64_t sent = 0;
        assert(tsuzuri_tz_chan_recv(c, &sent, 1) == TZR_OK);
        int64_t now = tzr_nanotime();
        /* Any dropped tick only advances the firing index further, so received tick `i` (0-based)
         * corresponds to firing `m >= i` whose deadline is at least `t0 + (i + 1) * ns`. */
        int64_t min_deadline = t0 + (int64_t)(i + 1) * args->ns;
        if (sent < min_deadline || now < min_deadline) args->early++;
        args->samples[i] = (double)(now - prev) / 1000000.0;
        prev = now;
    }
    (void)tsuzuri_tz_timer_stop(t);
    tsuzuri_tz_timer_free(t);
    drop_timer_chan(c);
}

static int run_suite(int reps) {
    assert(reps > 0 && reps <= 10000);
    /* Warm up the timer thread once so handle creation is complete before timing. */
    assert(tsuzuri_tz_sleep(100000) == 0);

    static const struct { const char *tag; int64_t ns; } sleeps[] = {
        { "100us", 100000 },
        { "1ms",   1000000 },
        { "2ms",   2000000 },
        { "5ms",   5000000 },
        { "10ms",  10000000 },
        { "20ms",  20000000 },
    };
    double *samples = calloc((size_t)reps, sizeof *samples);
    assert(samples != NULL);

    for (size_t k = 0; k < sizeof(sleeps) / sizeof(sleeps[0]); k++) {
        char name[64];
        snprintf(name, sizeof name, "sleep-main-%s", sleeps[k].tag);
        int early = 0;
        double cpu0 = process_cpu_ms();
        int64_t wall0 = tzr_nanotime();
        for (int i = 0; i < reps; i++) {
            int64_t t0 = tzr_nanotime();
            assert(tsuzuri_tz_sleep(sleeps[k].ns) == 0);
            int64_t dt = tzr_nanotime() - t0;
            if (dt < sleeps[k].ns) early++;
            samples[i] = (double)dt / 1000000.0;
        }
        double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
        double cpu_ms = process_cpu_ms() - cpu0;
        emit_stats(name, samples, reps, early, wall_ms, cpu_ms);
    }

    for (size_t k = 0; k < sizeof(sleeps) / sizeof(sleeps[0]); k++) {
        char name[64];
        snprintf(name, sizeof name, "sleep-g-%s", sleeps[k].tag);
        sleep_g_args args = { .ns = sleeps[k].ns, .reps = reps, .samples = samples, .early = 0 };
        double cpu0 = process_cpu_ms();
        int64_t wall0 = tzr_nanotime();
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(sleep_g_worker, &args);
        assert(tsuzuri_tz_scope_leave(scope) == 0);
        double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
        double cpu_ms = process_cpu_ms() - cpu0;
        emit_stats(name, samples, reps, args.early, wall_ms, cpu_ms);
    }

    static const struct { const char *tag; int64_t ns; } short_set[] = {
        { "1ms",  1000000 },
        { "5ms",  5000000 },
        { "20ms", 20000000 },
    };
    for (size_t k = 0; k < sizeof(short_set) / sizeof(short_set[0]); k++) {
        char name[64];
        snprintf(name, sizeof name, "after-%s", short_set[k].tag);
        after_g_args args = { .ns = short_set[k].ns, .reps = reps, .samples = samples, .early = 0 };
        double cpu0 = process_cpu_ms();
        int64_t wall0 = tzr_nanotime();
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(after_g_worker, &args);
        assert(tsuzuri_tz_scope_leave(scope) == 0);
        double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
        double cpu_ms = process_cpu_ms() - cpu0;
        emit_stats(name, samples, reps, args.early, wall_ms, cpu_ms);
    }

    for (size_t k = 0; k < sizeof(short_set) / sizeof(short_set[0]); k++) {
        char name[64];
        snprintf(name, sizeof name, "ticker-%s", short_set[k].tag);
        ticker_g_args args = { .ns = short_set[k].ns, .reps = reps, .samples = samples, .early = 0 };
        double cpu0 = process_cpu_ms();
        int64_t wall0 = tzr_nanotime();
        void *scope = tsuzuri_tz_scope_enter();
        tsuzuri_tz_go(ticker_g_worker, &args);
        assert(tsuzuri_tz_scope_leave(scope) == 0);
        double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
        double cpu_ms = process_cpu_ms() - cpu0;
        emit_stats(name, samples, reps, args.early, wall_ms, cpu_ms);
    }

    free(samples);
    return 0;
}

typedef struct {
    int64_t duration_ns;
    int64_t ticks;
} ticker_cpu_args;

static void ticker_cpu_worker(void *env) {
    ticker_cpu_args *args = env;
    tzr_chan *block = alloc_timer_chan();
    void *t = tsuzuri_tz_timer_new(block, free_timer_chan, 1000000, 1000000, TZR_TIMER_TICK, 1,
                                   NULL, NULL, NULL);
    tzr_chan *c = tsuzuri_tz_timer_chan(t);
    int64_t limit = tzr_nanotime() + args->duration_ns;
    while (tzr_nanotime() < limit) {
        int64_t sent = 0;
        assert(tsuzuri_tz_chan_recv(c, &sent, 1) == TZR_OK);
        args->ticks++;
    }
    (void)tsuzuri_tz_timer_stop(t);
    tsuzuri_tz_timer_free(t);
    drop_timer_chan(c);
}

static int run_ticker_cpu(int duration_ms) {
    assert(duration_ms > 0 && duration_ms <= 60000);
    assert(tsuzuri_tz_sleep(100000) == 0);
    ticker_cpu_args args = { .duration_ns = (int64_t)duration_ms * 1000000, .ticks = 0 };
    double cpu0 = process_cpu_ms();
    int64_t wall0 = tzr_nanotime();
    void *scope = tsuzuri_tz_scope_enter();
    tsuzuri_tz_go(ticker_cpu_worker, &args);
    assert(tsuzuri_tz_scope_leave(scope) == 0);
    double wall_ms = (double)(tzr_nanotime() - wall0) / 1000000.0;
    double cpu_ms = process_cpu_ms() - cpu0;
    if (cpu_ms < 0.0) cpu_ms = 0.0;
    printf("{\"mode\":\"ticker-cpu\",\"duration_ms\":%d,\"ticks\":%" PRId64 ","
           "\"wall_ms\":%.4f,\"cpu_ms\":%.4f,\"hires\":%d}\n",
           duration_ms, args.ticks, wall_ms, cpu_ms, current_timer_hires());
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
    if (argc == 3 && strcmp(argv[1], "suite") == 0) {
        return run_suite(parse_positive_int(argv[2], 10000));
    }
    if (argc == 3 && strcmp(argv[1], "ticker-cpu") == 0) {
        return run_ticker_cpu(parse_positive_int(argv[2], 60000));
    }
    fprintf(stderr, "usage: timers suite <reps> | timers ticker-cpu <duration_ms>\n");
    return 2;
}
