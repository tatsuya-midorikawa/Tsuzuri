#undef NDEBUG
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#if defined(_WIN32)
#include <windows.h>
#else
#include <pthread.h>
#include <time.h>
#endif

typedef void (*gb37_cb)(int64_t);

typedef struct {
    gb37_cb cb;
    int64_t token;
} gb37_job;

static _Atomic int g_taken = 0;

static void gb37_sleep_ms(int ms) {
#if defined(_WIN32)
    Sleep((DWORD)ms);
#else
    struct timespec ts = { ms / 1000, (long)(ms % 1000) * 1000000L };
    nanosleep(&ts, NULL);
#endif
}

static void gb37_run(void *arg) {
    gb37_job *job = (gb37_job *)arg;
    gb37_cb cb = job->cb;
    int64_t token = job->token;
    free(job);
    gb37_sleep_ms(20);
    cb(token);
}

#if defined(_WIN32)
static DWORD WINAPI gb37_win(LPVOID arg) { gb37_run(arg); return 0; }
#else
static void *gb37_posix(void *arg) { gb37_run(arg); return NULL; }
#endif

void gb37_spawn_delayed(gb37_cb cb, int64_t token) {
    gb37_job *job = (gb37_job *)malloc(sizeof *job);
    if (!job) abort();
    job->cb = cb;
    job->token = token;
#if defined(_WIN32)
    HANDLE th = CreateThread(NULL, 0, gb37_win, job, 0, NULL);
    if (!th) abort();
    CloseHandle(th);
#else
    pthread_t th;
    if (pthread_create(&th, NULL, gb37_posix, job) != 0) abort();
    pthread_detach(th);
#endif
}

void gb37_reset_taken(void) {
    atomic_store(&g_taken, 0);
}

void gb37_wait_taken(void) {
    while (!atomic_load(&g_taken)) {
        gb37_sleep_ms(1);
    }
}

int64_t gb37_taken(int64_t value) {
    atomic_store(&g_taken, 1);
    gb37_sleep_ms(20);
    return value;
}
