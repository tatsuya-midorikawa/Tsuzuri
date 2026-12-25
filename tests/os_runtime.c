// The file table of src/runtime/os.c on its own (G79): a File.close of a handle that another call is using.
// tests/os_api.rs builds this file with the host's clang and runs it with a scratch directory.
//
// The runtime resolves a handle and then asks the system to read or write. A close of the handle and an open of
// another file between the two used to give the descriptor number (Windows: the HANDLE value) of the closed
// file to the new one, and the call read or wrote the new file. The first stages put that close and open exactly
// there: os.c is compiled with `read` and `write` (`ReadFile` and `WriteFile`) replaced by functions that first
// run a step of the test. The stage after them lets two threads meet by chance.
//
// G82: the close of a regular file waits for the calls that use it and closes the descriptor itself, so the close
// in the window is another thread's, and the descriptor is closed when it returns. The read of a pipe may never
// end, so the close of a pipe does not wait: the last stage closes one in the middle of a read.
#undef NDEBUG
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#if defined(_WIN32) && !defined(_CRT_SECURE_NO_WARNINGS)
#define _CRT_SECURE_NO_WARNINGS
#endif

// Every system header of os.c comes before the replacements, so that they change the calls and no declaration.
#include <errno.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <bcrypt.h>
#include <limits.h>
#else
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <spawn.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#if defined(__APPLE__)
#include <crt_externs.h>
#include <sys/random.h>
#endif
#endif

// Runs once, inside the next read or write of the runtime: after the handle is resolved, before the system call.
static void (*tz_test_in_use)(void);

static void tz_test_fire(void) {
    void (*step)(void) = tz_test_in_use;
    if (step == NULL) return;
    tz_test_in_use = NULL;
    step();
}

#if defined(_WIN32)
static BOOL tz_test_read_file(HANDLE file, LPVOID data, DWORD size, LPDWORD done, LPOVERLAPPED overlapped) {
    tz_test_fire();
    return ReadFile(file, data, size, done, overlapped);
}
static BOOL tz_test_write_file(HANDLE file, LPCVOID data, DWORD size, LPDWORD done, LPOVERLAPPED overlapped) {
    tz_test_fire();
    return WriteFile(file, data, size, done, overlapped);
}
#define ReadFile tz_test_read_file
#define WriteFile tz_test_write_file
#else
// GA23: while a stage sets the limit, a request above it fails with EINVAL and moves nothing, as macOS
// refuses one above INT_MAX; the largest request is kept for the check.
static size_t tz_test_io_limit;
static size_t tz_test_io_largest;

static int tz_test_refuses(size_t size) {
    if (tz_test_io_limit == 0) return 0;
    if (size > tz_test_io_largest) tz_test_io_largest = size;
    if (size <= tz_test_io_limit) return 0;
    errno = EINVAL;
    return 1;
}

static ssize_t tz_test_read(int descriptor, void *data, size_t size) {
    tz_test_fire();
    if (tz_test_refuses(size)) return -1;
    return read(descriptor, data, size);
}
static ssize_t tz_test_write(int descriptor, const void *data, size_t size) {
    tz_test_fire();
    if (tz_test_refuses(size)) return -1;
    return write(descriptor, data, size);
}
#define read tz_test_read
#define write tz_test_write

// GC98: fires once right after pipe/pipe2 succeeds, before os.c sets FD_CLOEXEC with fcntl on macOS.
static void (*_Atomic tz_test_after_pipe)(void);
static atomic_int tz_test_child_started;

static void tz_test_pipe_fire(void) {
    void (*step)(void) = atomic_exchange(&tz_test_after_pipe, NULL);
    if (step != NULL) step();
}

static int tz_test_pipe(int ends[2]) {
    int result = pipe(ends);
    if (result == 0) tz_test_pipe_fire();
    return result;
}
#define pipe tz_test_pipe

#if defined(__linux__)
static int tz_test_pipe2(int ends[2], int flags) {
    int result = pipe2(ends, flags);
    if (result == 0) tz_test_pipe_fire();
    return result;
}
#define pipe2 tz_test_pipe2
#endif

static int tz_test_posix_spawnp(pid_t *child, const char *file, const posix_spawn_file_actions_t *actions,
                                const posix_spawnattr_t *attributes, char *const argv[], char *const envp[]) {
    int result = posix_spawnp(child, file, actions, attributes, argv, envp);
    atomic_store(&tz_test_child_started, 1);
    return result;
}
#define posix_spawnp tz_test_posix_spawnp
#endif

#define TZ_OS_IO_CHUNK ((size_t)7)

#include "../src/runtime/os.c"

// PM23: tracks live blocks and requested sizes of tsuzuri_alloc / tsuzuri_free.
static _Atomic int64_t tz_test_live_blocks;
static _Atomic int64_t tz_test_alloc_calls;
static _Atomic int64_t tz_test_last_alloc_size;

void *tsuzuri_alloc(int64_t size) {
    void *pointer = malloc((size_t)size);
    if (pointer == NULL) abort();
    atomic_fetch_add(&tz_test_live_blocks, 1);
    atomic_fetch_add(&tz_test_alloc_calls, 1);
    atomic_store(&tz_test_last_alloc_size, size);
    return pointer;
}

void tsuzuri_free(void *pointer) {
    if (pointer != NULL) atomic_fetch_sub(&tz_test_live_blocks, 1);
    free(pointer);
}

// A failed check names its stage and the values, because a host that cannot be run locally reports nothing else.
static const char *stage = "start";

#define CHECK(condition)                                                                              \
    do {                                                                                              \
        if (!(condition)) {                                                                           \
            fprintf(stderr, "os_runtime: stage %s: line %d: %s\n", stage, __LINE__, #condition);       \
            exit(1);                                                                                  \
        }                                                                                             \
    } while (0)

#define CHECK_STATUS(actual, expected)                                                                \
    do {                                                                                              \
        int64_t tz_actual = (actual), tz_expected = (expected);                                       \
        if (tz_actual != tz_expected) {                                                               \
            fprintf(stderr, "os_runtime: stage %s: line %d: %s is %lld (kind %lld, code %lld), not %lld\n", stage, \
                    __LINE__, #actual, (long long)tz_actual, (long long)(tz_actual >> 32),            \
                    (long long)(tz_actual & 0xffffffff), (long long)tz_expected);                     \
            exit(1);                                                                                  \
        }                                                                                             \
    } while (0)

static char directory[2048];

static const char *path_of(const char *name) {
    static char paths[4][2304];
    static int next;
    char *path = paths[next++ % 4];
#if defined(_WIN32)
    snprintf(path, sizeof paths[0], "%s\\%s", directory, name);
#else
    snprintf(path, sizeof paths[0], "%s/%s", directory, name);
#endif
    return path;
}

static int64_t open_file(int32_t mode, const char *name) {
    const char *path = path_of(name);
    int64_t handle = tsuzuri_os_open(mode, (const unsigned char *)path, (int64_t)strlen(path));
    if (handle <= 0) {
        fprintf(stderr, "os_runtime: stage %s: open %s (mode %d) is %lld (kind %lld, code %lld)\n", stage, name, (int)mode,
                (long long)handle, (long long)(-handle >> 32), (long long)(-handle & 0xffffffff));
        exit(1);
    }
    return handle;
}

// The bytes of a file as the C library reads them, which is independent of the table under test.
static void expect_file(const char *name, const char *expected) {
    FILE *file = fopen(path_of(name), "rb");
    CHECK(file != NULL);
    char actual[64];
    size_t length = fread(actual, 1, sizeof actual - 1, file);
    fclose(file);
    actual[length] = '\0';
    if (strcmp(actual, expected) != 0) {
        fprintf(stderr, "os_runtime: stage %s: %s holds \"%s\", not \"%s\"\n", stage, name, actual, expected);
        exit(1);
    }
}

static void put_file(const char *name, const char *text) {
    FILE *file = fopen(path_of(name), "wb");
    CHECK(file != NULL);
    CHECK(fwrite(text, 1, strlen(text), file) == strlen(text));
    CHECK(fclose(file) == 0);
}

static const unsigned char *bytes(const char *text) {
    return (const unsigned char *)text;
}

#if !defined(_WIN32)
static void expect_bytes(const char *name, const unsigned char *expected, size_t expected_length) {
    FILE *file = fopen(path_of(name), "rb");
    CHECK(file != NULL);
    unsigned char *actual = malloc(expected_length + 1);
    CHECK(actual != NULL);
    size_t length = fread(actual, 1, expected_length + 1, file);
    int error = ferror(file);
    CHECK(fclose(file) == 0);
    CHECK(error == 0);
    if (length != expected_length || memcmp(actual, expected, expected_length) != 0) {
        fprintf(stderr, "os_runtime: stage %s: %s length %zu (expected %zu) or content mismatch\n",
                stage, name, length, expected_length);
        free(actual);
        exit(1);
    }
    free(actual);
}

static char chunks_fifo_path[2304];
static unsigned char chunks_fifo_payload[10000];

// GC98: concurrent Process.run holder launched inside the first pipe/pipe2 window.
static const char *overlap_exe;
static char overlap_args[2368];
static int64_t overlap_args_len;
static pthread_t overlap_thread;
static atomic_int overlap_done;
static int64_t overlap_status;
static struct tz_os_buffer overlap_output;

static void *overlap_holder(void *unused) {
    (void)unused;
    overlap_status = tsuzuri_os_spawn(&overlap_output, bytes(overlap_exe), (int64_t)strlen(overlap_exe),
                                      (const unsigned char *)overlap_args, overlap_args_len, bytes(""), 0);
    atomic_store(&overlap_done, 1);
    return NULL;
}

static void spawn_holder_after_pipe(void) {
    atomic_store(&tz_test_child_started, 0);
    CHECK(pthread_create(&overlap_thread, NULL, overlap_holder, NULL) == 0);
    while (!atomic_load(&tz_test_child_started)) sched_yield();
}

static void *write_chunks_fifo(void *unused) {
    (void)unused;
    FILE *file = fopen(chunks_fifo_path, "wb");
    if (file == NULL) return NULL;
    size_t written = fwrite(chunks_fifo_payload, 1, sizeof chunks_fifo_payload, file);
    (void)written;
    fclose(file);
    return NULL;
}
#endif

static int64_t victim;
static int64_t other;

#if defined(_WIN32)
typedef HANDLE test_thread;
#define TEST_THREAD_RESULT DWORD WINAPI
typedef HANDLE test_file;
#else
typedef pthread_t test_thread;
#define TEST_THREAD_RESULT void *
typedef int test_file;
#endif

static void start_thread(test_thread *thread, TEST_THREAD_RESULT body(void *)) {
#if defined(_WIN32)
    *thread = CreateThread(NULL, 0, body, NULL, 0, NULL);
    CHECK(*thread != NULL);
#else
    CHECK(pthread_create(thread, NULL, body, NULL) == 0);
#endif
}

static void join_thread(test_thread thread) {
#if defined(_WIN32)
    CHECK(WaitForSingleObject(thread, INFINITE) == WAIT_OBJECT_0);
    CHECK(CloseHandle(thread));
#else
    CHECK(pthread_join(thread, NULL) == 0);
#endif
}

static void lock_table(void) {
#if defined(_WIN32)
    AcquireSRWLockExclusive(&tz_os_files_lock);
#else
    tz_os_files_enter();
#endif
}

static void unlock_table(void) {
#if defined(_WIN32)
    ReleaseSRWLockExclusive(&tz_os_files_lock);
#else
    CHECK(pthread_mutex_unlock(&tz_os_files_lock) == 0);
#endif
}

// The thread that closes the victim while another thread uses it, the descriptor (Windows: the HANDLE) that the
// victim has in the table, and whether that was still open when the close returned.
static test_thread closer;
static atomic_int closer_done;
static int64_t closer_status;
static test_file victim_file;
static int closer_left_open;

static int victim_file_is_open(void) {
#if defined(_WIN32)
    DWORD flags;
    return GetHandleInformation(victim_file, &flags) != 0;
#else
    return fcntl(victim_file, F_GETFD) != -1;
#endif
}

static TEST_THREAD_RESULT close_victim(void *unused) {
    (void)unused;
    closer_status = tsuzuri_os_close(victim);
    closer_left_open = victim_file_is_open();
    atomic_store(&closer_done, 1);
    return 0;
}

static size_t victim_slot(void) {
    return (size_t)((uint64_t)victim & UINT64_C(0xffffffff)) - 1;
}

static void start_close(void) {
    lock_table();
#if defined(_WIN32)
    victim_file = tz_os_files[victim_slot()].handle;
#else
    victim_file = tz_os_files[victim_slot()].descriptor;
#endif
    unlock_table();
    atomic_store(&closer_done, 0);
    start_thread(&closer, close_victim);
}

// Closes the victim, a regular file that the calling thread is using, from another thread, and returns when that
// close waits for the use: the handle is dead, the close is one more user of the slot, and it has not returned.
static void close_behind(void) {
    start_close();
    for (;;) {
        lock_table();
        const struct tz_os_file *file = &tz_os_files[victim_slot()];
        int waits = file->generation == 0 && file->uses == 2;
        unlock_table();
        if (waits) break;
        CHECK(!atomic_load(&closer_done));
#if defined(_WIN32)
        SwitchToThread();
#else
        sched_yield();
#endif
    }
}

// The call that the close waited for has ended: the close succeeded, and the descriptor was closed when it returned.
static void close_ended(void) {
    join_thread(closer);
    CHECK_STATUS(closer_status, 0);
    CHECK(!closer_left_open);
}

// What another thread does in the window: it closes the handle in use, and another file is opened for writing. The
// close waits for the call, the handle is dead already: a later call with it is refused at once, and a second
// close finds nothing.
static void close_and_open_for_writing(void) {
    CHECK_STATUS(tsuzuri_os_write_slice(victim, bytes("in"), 2), 0);
    close_behind();
    other = open_file(1, "other.txt");
    CHECK_STATUS(tsuzuri_os_write_slice(victim, bytes("late"), 4), tz_os_bad_handle());
    CHECK_STATUS(tsuzuri_os_close(victim), tz_os_bad_handle());
}

static void close_and_open_for_reading(void) {
    close_behind();
    other = open_file(0, "other.txt");
    unsigned char byte;
    CHECK_STATUS(tsuzuri_os_read_into(victim, &byte, 1), -tz_os_bad_handle());
}

// The call that was in progress wrote the file it started with; the handle is closed afterwards, and the file
// opened in the window holds only what was written to it.
static void finish_writing(int64_t status) {
    CHECK(tz_test_in_use == NULL);
    close_ended();
    CHECK_STATUS(status, 0);
    CHECK_STATUS(tsuzuri_os_write_slice(victim, bytes("late"), 4), tz_os_bad_handle());
    CHECK_STATUS(tsuzuri_os_close(victim), tz_os_bad_handle());
    CHECK_STATUS(tsuzuri_os_write_slice(other, bytes("other"), 5), 0);
    CHECK_STATUS(tsuzuri_os_close(other), 0);
    expect_file("victim.txt", "invictim");
    expect_file("other.txt", "other");
    CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
}

static void finish_reading(const unsigned char *data, int64_t length) {
    CHECK(tz_test_in_use == NULL);
    close_ended();
    CHECK(length == 6 && memcmp(data, "victim", 6) == 0);
    unsigned char rest[8];
    CHECK_STATUS(tsuzuri_os_read_into(victim, rest, 8), -tz_os_bad_handle());
    CHECK_STATUS(tsuzuri_os_read_into(other, rest, 8), 5);
    CHECK(memcmp(rest, "other", 5) == 0);
    CHECK_STATUS(tsuzuri_os_close(other), 0);
    CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
}

// The handle that the closing thread has open now (0: none yet), and its signal to stop.
static _Atomic int64_t shared;
static atomic_int stop;
static _Atomic int64_t written;

// Writes one byte to whatever handle the other thread publishes. Each call ends in success or in the closed
// handle's error; anything else, and any byte in a file of the other thread, is the defect.
static TEST_THREAD_RESULT writer(void *unused) {
    (void)unused;
    while (!atomic_load(&stop)) {
        int64_t handle = atomic_load(&shared);
        if (handle == 0) continue;
        int64_t status = tsuzuri_os_write_slice(handle, bytes("W"), 1);
        if (status == 0) {
            atomic_fetch_add(&written, 1);
        } else if (status != tz_os_bad_handle()) {
            fprintf(stderr, "os_runtime: stage threads: a write is %lld (kind %lld, code %lld)\n", (long long)status,
                    (long long)(status >> 32), (long long)(status & 0xffffffff));
            exit(1);
        }
    }
    return 0;
}

// The read of the pipe: it says when it is inside the runtime's read, and what it got in the end.
static atomic_int pipe_reading;
static int64_t pipe_received;
static unsigned char pipe_byte;

static void pipe_read_begins(void) {
    atomic_store(&pipe_reading, 1);
}

static TEST_THREAD_RESULT pipe_reader(void *unused) {
    (void)unused;
    pipe_received = tsuzuri_os_read_into(victim, &pipe_byte, 1);
    return 0;
}

static void wait_a_moment(void) {
#if defined(_WIN32)
    Sleep(10);
#else
    struct timespec moment = {0, 10 * 1000000L};
    nanosleep(&moment, NULL);
#endif
}

// PM23: helpers for whole-file single-buffer read and concurrent growth / truncation tests.
static char whole_target_path[2304];
static unsigned char whole_extra_bytes[2000];
static size_t whole_extra_length;
static int64_t whole_truncate_length;

static void write_whole_file(const char *path, const unsigned char *data, size_t length) {
    FILE *file = fopen(path, "wb");
    CHECK(file != NULL);
    if (length > 0) CHECK(fwrite(data, 1, length, file) == length);
    CHECK(fclose(file) == 0);
}

static void whole_append_before_read(void) {
#if defined(_WIN32)
    int64_t status = 0;
    wchar_t *wpath = tz_os_wide(whole_target_path, NULL, &status);
    CHECK(wpath != NULL);
    HANDLE h = tz_os_open_file(wpath, FILE_APPEND_DATA, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL);
    free(wpath);
    CHECK(h != INVALID_HANDLE_VALUE);
    DWORD put = 0;
    CHECK(WriteFile(h, whole_extra_bytes, (DWORD)whole_extra_length, &put, NULL) && put == (DWORD)whole_extra_length);
    CHECK(CloseHandle(h));
#else
    FILE *file = fopen(whole_target_path, "ab");
    CHECK(file != NULL);
    CHECK(fwrite(whole_extra_bytes, 1, whole_extra_length, file) == whole_extra_length);
    CHECK(fclose(file) == 0);
#endif
}

static void whole_truncate_before_read(void) {
#if defined(_WIN32)
    int64_t status = 0;
    wchar_t *wpath = tz_os_wide(whole_target_path, NULL, &status);
    CHECK(wpath != NULL);
    HANDLE h = tz_os_open_file(wpath, GENERIC_WRITE, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL);
    free(wpath);
    CHECK(h != INVALID_HANDLE_VALUE);
    LARGE_INTEGER pos;
    pos.QuadPart = whole_truncate_length;
    CHECK(SetFilePointerEx(h, pos, NULL, FILE_BEGIN));
    CHECK(SetEndOfFile(h));
    CHECK(CloseHandle(h));
#else
    CHECK(truncate(whole_target_path, (off_t)whole_truncate_length) == 0);
#endif
}

// PM22: multiple threads race on the very first file-table lock initialization (`tz_once`).
static atomic_int first_init_ready;
static atomic_int first_init_go;
static char first_init_path[2304];

static TEST_THREAD_RESULT first_init_worker(void *unused) {
    (void)unused;
    atomic_fetch_add(&first_init_ready, 1);
    while (!atomic_load(&first_init_go)) {
#if defined(_WIN32)
        SwitchToThread();
#else
        sched_yield();
#endif
    }
    int64_t handle = tsuzuri_os_open(0, bytes(first_init_path), (int64_t)strlen(first_init_path));
    CHECK(handle > 0);
    unsigned char buf[4];
    int64_t got = tsuzuri_os_read_into(handle, buf, 2);
    CHECK(got == 2 && buf[0] == 'o' && buf[1] == 'k');
    CHECK_STATUS(tsuzuri_os_close(handle), 0);
    return 0;
}

int main(int argc, char **argv) {
#if !defined(_WIN32)
    if (argc == 3 && strcmp(argv[1], "--spawn-child") == 0) {
        if (fcntl(STDIN_FILENO, F_GETFD) == -1 || fcntl(STDOUT_FILENO, F_GETFD) == -1 || fcntl(STDERR_FILENO, F_GETFD) == -1) {
            return 10;
        }
        unsigned char incoming[8];
        ssize_t got = read(STDIN_FILENO, incoming, sizeof incoming);
        if (got != 2 || incoming[0] != 'i' || incoming[1] != 'n') return 11;
        int limit = atoi(argv[2]);
        int open_count = 0;
        for (int fd = 0; fd < limit; fd++) {
            if (fcntl(fd, F_GETFD) != -1) {
                open_count++;
            } else if (errno != EBADF) {
                return 12;
            }
        }
        char summary[32];
        int summary_len = snprintf(summary, sizeof summary, "%d", open_count);
        if (summary_len <= 0 || write(STDOUT_FILENO, summary, (size_t)summary_len) != summary_len) return 13;
        if (write(STDERR_FILENO, "err", 3) != 3) return 14;
        return 0;
    }
    if (argc == 2 && strcmp(argv[1], "--spawn-cat") == 0) {
        unsigned char buf[64];
        for (;;) {
            ssize_t got = read(STDIN_FILENO, buf, sizeof buf);
            if (got == 0) return 0;
            if (got < 0) {
                if (errno == EINTR) continue;
                return 20;
            }
            ssize_t put = 0;
            while (put < got) {
                ssize_t step = write(STDOUT_FILENO, buf + put, (size_t)(got - put));
                if (step < 0) {
                    if (errno == EINTR) continue;
                    return 21;
                }
                put += step;
            }
        }
    }
    if (argc == 3 && strcmp(argv[1], "--hold-child") == 0) {
        int fd = open(argv[2], O_RDWR);
        if (fd < 0) return 30;
        struct pollfd waiting = {fd, POLLIN, 0};
        int ready = 0;
        do {
            ready = poll(&waiting, 1, 5000);
        } while (ready < 0 && errno == EINTR);
        if (ready <= 0) {
            close(fd);
            return 99;
        }
        unsigned char byte = 0;
        ssize_t got = read(fd, &byte, 1);
        close(fd);
        return got == 1 && byte == 'R' ? 0 : 31;
    }
#endif
    if (argc != 2 || strlen(argv[1]) >= sizeof directory) {
        fprintf(stderr, "usage: os_runtime <scratch directory>\n");
        return 2;
    }
    strcpy(directory, argv[1]);
#if !defined(_WIN32)
    // The lowest free descriptor number now is the lowest free one at the end when no descriptor is left open.
    int lowest = dup(0);
    CHECK(lowest >= 0 && close(lowest) == 0);
#endif

    // PM22: must run before any other stage so tz_os_files_ready is still 0 when all threads call open_file.
    stage = "first_init";
    fprintf(stderr, "os_runtime: %s\n", stage);
    {
        int path_len = snprintf(first_init_path, sizeof first_init_path, "%s", path_of("first_init.txt"));
        CHECK(path_len > 0 && (size_t)path_len < sizeof first_init_path);
        put_file("first_init.txt", "ok");
        enum { FIRST_INIT_THREADS = 8 };
        test_thread starters[FIRST_INIT_THREADS];
        atomic_store(&first_init_ready, 0);
        atomic_store(&first_init_go, 0);
        for (int i = 0; i < FIRST_INIT_THREADS; i++) start_thread(&starters[i], first_init_worker);
        while (atomic_load(&first_init_ready) < FIRST_INIT_THREADS) {
#if defined(_WIN32)
            SwitchToThread();
#else
            sched_yield();
#endif
        }
        atomic_store(&first_init_go, 1);
        for (int i = 0; i < FIRST_INIT_THREADS; i++) join_thread(starters[i]);
        CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
    }

    stage = "write_slice";
    fprintf(stderr, "os_runtime: %s\n", stage);
    victim = open_file(1, "victim.txt");
    tz_test_in_use = close_and_open_for_writing;
    finish_writing(tsuzuri_os_write_slice(victim, bytes("victim"), 6));

    stage = "write";
    fprintf(stderr, "os_runtime: %s\n", stage);
    victim = open_file(1, "victim.txt");
    tz_test_in_use = close_and_open_for_writing;
    struct tz_os_buffer output;
    finish_writing(tsuzuri_os_handle(&output, 1, victim, 0, bytes("victim"), 6));
    CHECK(output.data == NULL && output.length == 0);

    stage = "read_into";
    fprintf(stderr, "os_runtime: %s\n", stage);
    put_file("victim.txt", "victim");
    put_file("other.txt", "other");
    victim = open_file(0, "victim.txt");
    tz_test_in_use = close_and_open_for_reading;
    unsigned char data[8];
    int64_t received = tsuzuri_os_read_into(victim, data, 6);
    finish_reading(data, received);

    stage = "read";
    fprintf(stderr, "os_runtime: %s\n", stage);
    victim = open_file(0, "victim.txt");
    tz_test_in_use = close_and_open_for_reading;
    CHECK_STATUS(tsuzuri_os_handle(&output, 0, victim, 6, NULL, 0), 0);
    finish_reading(output.data, output.length);
    tsuzuri_free(output.data);

    // A thread writes to the handle that this thread opens, publishes and closes, while this thread opens, writes
    // and closes another file each time. No byte of the first thread may reach that file.
    stage = "threads";
    fprintf(stderr, "os_runtime: %s\n", stage);
    test_thread thread;
    start_thread(&thread, writer);
    for (int round = 0; round < 1000; round++) {
        int64_t handle = open_file(2, "victim.txt");
        atomic_store(&shared, handle);
        CHECK_STATUS(tsuzuri_os_write_slice(handle, bytes("m"), 1), 0);
        CHECK_STATUS(tsuzuri_os_close(handle), 0);
        int64_t mine = open_file(1, "other.txt");
        CHECK_STATUS(tsuzuri_os_write_slice(mine, bytes("o"), 1), 0);
        CHECK_STATUS(tsuzuri_os_close(mine), 0);
        expect_file("other.txt", "o");
    }
    atomic_store(&stop, 1);
    join_thread(thread);
    fprintf(stderr, "os_runtime: threads: %lld writes reached the closing handle's file\n", (long long)atomic_load(&written));
    CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);

    // G82: a thread reads a pipe that nothing is written to, and this thread closes the handle (from a third thread,
    // so that a close that waited would fail here instead of stopping the test). The close returns at once with the
    // descriptor still open, which the read gives back when a byte ends it.
    stage = "pipe";
    fprintf(stderr, "os_runtime: %s\n", stage);
#if defined(_WIN32)
    char pipe_path[96];
    snprintf(pipe_path, sizeof pipe_path, "\\\\.\\pipe\\tsuzuri-os-runtime-%lu", (unsigned long)GetCurrentProcessId());
    HANDLE far_end = CreateNamedPipeA(pipe_path, PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 16, 16, 0, NULL);
    CHECK(far_end != INVALID_HANDLE_VALUE);
    victim = tsuzuri_os_open(0, (const unsigned char *)pipe_path, (int64_t)strlen(pipe_path));
    CHECK_STATUS(victim > 0 ? 0 : -victim, 0);
#else
    // A reader that does not wait lets the writer open, and the writer lets the runtime's reader open.
    const char *pipe_path = path_of("pipe");
    CHECK(mkfifo(pipe_path, 0600) == 0);
    int near_end = open(pipe_path, O_RDONLY | O_NONBLOCK);
    int far_end = open(pipe_path, O_WRONLY);
    CHECK(near_end >= 0 && far_end >= 0);
    victim = open_file(0, "pipe");
    CHECK(close(near_end) == 0);
#endif
    tz_test_in_use = pipe_read_begins;
    start_thread(&thread, pipe_reader);
    while (!atomic_load(&pipe_reading)) wait_a_moment();
    start_close();
    for (int waited = 0; !atomic_load(&closer_done); waited++) {
        CHECK(waited < 3000);
        wait_a_moment();
    }
    join_thread(closer);
    CHECK_STATUS(closer_status, 0);
    CHECK(closer_left_open);
    unsigned char rest;
    CHECK_STATUS(tsuzuri_os_read_into(victim, &rest, 1), -tz_os_bad_handle());
#if defined(_WIN32)
    DWORD put = 0;
    CHECK(WriteFile(far_end, "p", 1, &put, NULL) && put == 1);
#else
    CHECK(write(far_end, "p", 1) == 1);
#endif
    join_thread(thread);
    CHECK(pipe_received == 1 && pipe_byte == 'p');
    CHECK(!victim_file_is_open());
    CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
#if defined(_WIN32)
    CHECK(CloseHandle(far_end));
#else
    CHECK(close(far_end) == 0);
#endif

#if !defined(_WIN32)
    // G98: a spawned child receives only descriptors 0, 1, and 2. On macOS, POSIX_SPAWN_CLOEXEC_DEFAULT also
    // withholds descriptors that have not reached fcntl(FD_CLOEXEC) yet, and addinherit_np keeps 0, 1, and 2 open
    // when a closed standard stream in the parent puts a pipe end on its own target number.
    stage = "spawn";
    fprintf(stderr, "os_runtime: %s\n", stage);
    {
        const int fd_limit = 256;
        int expected_open = 3;
#if defined(__APPLE__)
        int unmarked[2] = {-1, -1};
        CHECK(pipe(unmarked) == 0);
        CHECK(unmarked[0] < fd_limit && unmarked[1] < fd_limit);
#else
        for (int fd = 3; fd < fd_limit; fd++) {
            int flags = fcntl(fd, F_GETFD);
            if (flags != -1 && (flags & FD_CLOEXEC) == 0) expected_open++;
        }
#endif
        int64_t held = open_file(0, "victim.txt");
        CHECK(tz_os_files[((uint64_t)held & UINT64_C(0xffffffff)) - 1].descriptor < fd_limit);
        int saved_std[3];
        for (int s = 0; s < 3; s++) {
            saved_std[s] = fcntl(s, F_DUPFD_CLOEXEC, 16);
            CHECK(saved_std[s] >= 16 && saved_std[s] < fd_limit);
        }
        char child_args[48];
        int arg1_len = (int)strlen("--spawn-child");
        memcpy(child_args, "--spawn-child", (size_t)arg1_len + 1);
        int arg2_len = snprintf(child_args + arg1_len + 1, sizeof child_args - (size_t)arg1_len - 1, "%d", fd_limit);
        CHECK(arg2_len > 0);
        int64_t child_args_len = (int64_t)(arg1_len + 1 + arg2_len + 1);
        char expected_stdout[32];
        int expected_stdout_len = snprintf(expected_stdout, sizeof expected_stdout, "%d", expected_open);
        CHECK(expected_stdout_len > 0);

        for (int mask = 0; mask < 8; mask++) {
            for (int s = 0; s < 3; s++) {
                if (mask & (1 << s)) CHECK(close(s) == 0);
            }
            struct tz_os_buffer spawned;
            int64_t spawn_status = tsuzuri_os_spawn(
                &spawned, bytes(argv[0]), (int64_t)strlen(argv[0]), (const unsigned char *)child_args, child_args_len,
                bytes("in"), 2);
            for (int s = 0; s < 3; s++) {
                if (mask & (1 << s)) CHECK(dup2(saved_std[s], s) == s);
            }
            CHECK_STATUS(spawn_status, 0);
            CHECK(spawned.length >= 24);
            uint32_t exit_code = (uint32_t)spawned.data[0] | ((uint32_t)spawned.data[1] << 8)
                | ((uint32_t)spawned.data[2] << 16) | ((uint32_t)spawned.data[3] << 24);
            uint32_t term_sig = (uint32_t)spawned.data[4] | ((uint32_t)spawned.data[5] << 8)
                | ((uint32_t)spawned.data[6] << 16) | ((uint32_t)spawned.data[7] << 24);
            uint64_t out_len = 0, err_len = 0;
            for (int b = 0; b < 8; b++) {
                out_len |= (uint64_t)spawned.data[8 + b] << (8 * b);
                err_len |= (uint64_t)spawned.data[16 + b] << (8 * b);
            }
            CHECK(exit_code == 0 && term_sig == 0);
            CHECK(out_len == (uint64_t)expected_stdout_len
                  && memcmp(spawned.data + 24, expected_stdout, (size_t)expected_stdout_len) == 0);
            CHECK(err_len == 3 && memcmp(spawned.data + 24 + out_len, "err", 3) == 0);
            tsuzuri_free(spawned.data);
        }

        for (int s = 0; s < 3; s++) CHECK(close(saved_std[s]) == 0);
        CHECK_STATUS(tsuzuri_os_close(held), 0);
#if defined(__APPLE__)
        CHECK(close(unmarked[0]) == 0 && close(unmarked[1]) == 0);
#endif
        CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
    }

    // GC98: spawning a second child between pipe/pipe2 and fcntl(FD_CLOEXEC) must not leak the first
    // child's stdin pipe to the second child (Linux uses pipe2(O_CLOEXEC); macOS uses POSIX_SPAWN_CLOEXEC_DEFAULT).
    stage = "spawn_pipe_overlap";
    fprintf(stderr, "os_runtime: %s\n", stage);
    {
        const char *hold_fifo = path_of("gc98-hold.fifo");
        unlink(hold_fifo);
        CHECK(mkfifo(hold_fifo, 0600) == 0);
        overlap_exe = argv[0];
        const char *flag = "--hold-child";
        size_t flag_len = strlen(flag);
        size_t fifo_len = strlen(hold_fifo);
        CHECK(flag_len + 1 + fifo_len + 1 <= sizeof overlap_args);
        memcpy(overlap_args, flag, flag_len + 1);
        memcpy(overlap_args + flag_len + 1, hold_fifo, fifo_len + 1);
        overlap_args_len = (int64_t)(flag_len + 1 + fifo_len + 1);
        atomic_store(&overlap_done, 0);
        atomic_store(&tz_test_after_pipe, spawn_holder_after_pipe);

        const char cat_args[] = "--spawn-cat";
        struct tz_os_buffer cat_out;
        int64_t cat_status = tsuzuri_os_spawn(&cat_out, bytes(argv[0]), (int64_t)strlen(argv[0]),
                                              (const unsigned char *)cat_args, (int64_t)sizeof cat_args,
                                              bytes("hi"), 2);
        CHECK(atomic_load(&tz_test_after_pipe) == NULL);
        // The holder must still be waiting on the FIFO when the first call returns; otherwise the
        // first call waited for the holder to exit because the holder inherited its pipe.
        int holder_still_running = !atomic_load(&overlap_done);
        int release_fd = open(hold_fifo, O_RDWR);
        CHECK(release_fd >= 0);
        CHECK(write(release_fd, "R", 1) == 1);
        CHECK(close(release_fd) == 0);
        CHECK(pthread_join(overlap_thread, NULL) == 0);
        CHECK(unlink(hold_fifo) == 0);

        CHECK(holder_still_running);
        CHECK_STATUS(cat_status, 0);
        CHECK(cat_out.length == 26 && memcmp(cat_out.data + 24, "hi", 2) == 0);
        uint32_t cat_code = (uint32_t)cat_out.data[0] | ((uint32_t)cat_out.data[1] << 8)
            | ((uint32_t)cat_out.data[2] << 16) | ((uint32_t)cat_out.data[3] << 24);
        CHECK(cat_code == 0);
        tsuzuri_free(cat_out.data);

        CHECK_STATUS(overlap_status, 0);
        CHECK(overlap_output.length >= 24);
        uint32_t hold_code = (uint32_t)overlap_output.data[0] | ((uint32_t)overlap_output.data[1] << 8)
            | ((uint32_t)overlap_output.data[2] << 16) | ((uint32_t)overlap_output.data[3] << 24);
        CHECK(hold_code == 0);
        tsuzuri_free(overlap_output.data);
    }

    // GA23: whole-file read/write and handle writes split requests at TZ_OS_IO_CHUNK so no single
    // read(2)/write(2) exceeds the limit (simulating macOS refusing requests above INT_MAX with EINVAL).
    stage = "chunks";
    fprintf(stderr, "os_runtime: %s\n", stage);
    {
        struct sigaction ignore_pipe;
        memset(&ignore_pipe, 0, sizeof ignore_pipe);
        ignore_pipe.sa_handler = SIG_IGN;
        struct sigaction previous_pipe;
        CHECK(sigaction(SIGPIPE, &ignore_pipe, &previous_pipe) == 0);

        unsigned char pattern[1000];
        for (size_t i = 0; i < sizeof pattern; i++) {
            pattern[i] = (unsigned char)((i * 7 + 3) & 255);
        }
        unsigned char doubled[2000];
        memcpy(doubled, pattern, sizeof pattern);
        memcpy(doubled + sizeof pattern, pattern, sizeof pattern);
        unsigned char tripled[3000];
        memcpy(tripled, doubled, sizeof doubled);
        memcpy(tripled + sizeof doubled, pattern, sizeof pattern);

        FILE *seed = fopen(path_of("chunks.bin"), "wb");
        CHECK(seed != NULL);
        CHECK(fwrite(pattern, 1, sizeof pattern, seed) == sizeof pattern);
        CHECK(fclose(seed) == 0);

        char kept_seed[1501];
        memset(kept_seed, 'k', 1500);
        kept_seed[1500] = '\0';
        put_file("kept.bin", kept_seed);

        int path_len = snprintf(chunks_fifo_path, sizeof chunks_fifo_path, "%s", path_of("chunks-fifo"));
        CHECK(path_len > 0 && (size_t)path_len < sizeof chunks_fifo_path);
        CHECK(mkfifo(chunks_fifo_path, 0600) == 0);
        for (size_t i = 0; i < sizeof chunks_fifo_payload; i++) {
            chunks_fifo_payload[i] = (unsigned char)((i * 13 + 5) & 255);
        }

        tz_test_io_limit = TZ_OS_IO_CHUNK;
        tz_test_io_largest = 0;

        // Whole-file read of a regular file (initial st_size + 1 exceeds TZ_OS_IO_CHUNK).
        struct tz_os_buffer output;
        const char *chunks_path = path_of("chunks.bin");
        CHECK_STATUS(tsuzuri_os_read(&output, 0, bytes(chunks_path), (int64_t)strlen(chunks_path)), 0);
        CHECK(output.length == (int64_t)sizeof pattern && memcmp(output.data, pattern, sizeof pattern) == 0);
        tsuzuri_free(output.data);

        // Whole-file write (op 0 truncate, op 1 append).
        const char *kept_path = path_of("kept.bin");
        CHECK_STATUS(tsuzuri_os_write(0, bytes(kept_path), (int64_t)strlen(kept_path), pattern, (int64_t)sizeof pattern), 0);
        expect_bytes("kept.bin", pattern, sizeof pattern);
        CHECK_STATUS(tsuzuri_os_write(1, bytes(kept_path), (int64_t)strlen(kept_path), pattern, (int64_t)sizeof pattern), 0);
        expect_bytes("kept.bin", doubled, sizeof doubled);

        // Handle writes (Write handle op 1 + write_slice, then Append handle write_slice).
        int64_t handle = open_file(1, "handle.bin");
        CHECK_STATUS(tsuzuri_os_handle(&output, 1, handle, 0, pattern, (int64_t)sizeof pattern), 0);
        CHECK_STATUS(tsuzuri_os_write_slice(handle, pattern, (int64_t)sizeof pattern), 0);
        CHECK_STATUS(tsuzuri_os_close(handle), 0);
        int64_t append_handle = open_file(2, "handle.bin");
        CHECK_STATUS(tsuzuri_os_write_slice(append_handle, pattern, (int64_t)sizeof pattern), 0);
        CHECK_STATUS(tsuzuri_os_close(append_handle), 0);
        expect_bytes("handle.bin", tripled, sizeof tripled);

        // Unknown-size input (FIFO, exercises initial 4096-byte buffer growth).
        test_thread fifo_writer;
        start_thread(&fifo_writer, write_chunks_fifo);
        CHECK_STATUS(tsuzuri_os_read(&output, 0, bytes(chunks_fifo_path), (int64_t)strlen(chunks_fifo_path)), 0);
        CHECK(output.length == (int64_t)sizeof chunks_fifo_payload
              && memcmp(output.data, chunks_fifo_payload, sizeof chunks_fifo_payload) == 0);
        tsuzuri_free(output.data);
        join_thread(fifo_writer);

        CHECK(tz_test_io_largest == TZ_OS_IO_CHUNK);
        tz_test_io_limit = 0;
        CHECK(sigaction(SIGPIPE, &previous_pipe, NULL) == 0);
        CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
    }
#endif

    // PM23: single-buffer whole-file read of regular files, concurrent append/truncate, and (POSIX) chunked read.
    {
        unsigned char base[1000];
        for (size_t i = 0; i < sizeof base; i++) base[i] = (unsigned char)((i * 17 + 11) & 255);
        for (size_t i = 0; i < sizeof whole_extra_bytes; i++) whole_extra_bytes[i] = (unsigned char)((i * 23 + 5) & 255);
        unsigned char grown_small[1003];
        memcpy(grown_small, base, sizeof base);
        memcpy(grown_small + sizeof base, whole_extra_bytes, 3);
        unsigned char grown_large[3000];
        memcpy(grown_large, base, sizeof base);
        memcpy(grown_large + sizeof base, whole_extra_bytes, sizeof whole_extra_bytes);

        int path_len = snprintf(whole_target_path, sizeof whole_target_path, "%s", path_of("whole.bin"));
        CHECK(path_len > 0 && (size_t)path_len < sizeof whole_target_path);

#if !defined(_WIN32)
        tz_test_io_limit = TZ_OS_IO_CHUNK;
        tz_test_io_largest = 0;
#endif
        struct tz_os_buffer whole_out;
        int64_t live_before;

        stage = "whole";
        fprintf(stderr, "os_runtime: %s\n", stage);
        write_whole_file(whole_target_path, base, sizeof base);
        live_before = atomic_load(&tz_test_live_blocks);
        atomic_store(&tz_test_alloc_calls, 0);
        atomic_store(&tz_test_last_alloc_size, 0);
        CHECK_STATUS(tsuzuri_os_read(&whole_out, 0, bytes(whole_target_path), (int64_t)strlen(whole_target_path)), 0);
        CHECK(whole_out.length == (int64_t)sizeof base && memcmp(whole_out.data, base, sizeof base) == 0);
        CHECK(atomic_load(&tz_test_alloc_calls) == 1);
        CHECK(atomic_load(&tz_test_last_alloc_size) == (int64_t)sizeof base);
        tsuzuri_free(whole_out.data);
        CHECK(atomic_load(&tz_test_live_blocks) == live_before);

        stage = "whole_grow";
        fprintf(stderr, "os_runtime: %s\n", stage);
        write_whole_file(whole_target_path, base, sizeof base);
        whole_extra_length = 3;
        tz_test_in_use = whole_append_before_read;
        live_before = atomic_load(&tz_test_live_blocks);
        CHECK_STATUS(tsuzuri_os_read(&whole_out, 0, bytes(whole_target_path), (int64_t)strlen(whole_target_path)), 0);
        CHECK(tz_test_in_use == NULL);
        CHECK(whole_out.length == (int64_t)sizeof grown_small && memcmp(whole_out.data, grown_small, sizeof grown_small) == 0);
        tsuzuri_free(whole_out.data);
        CHECK(atomic_load(&tz_test_live_blocks) == live_before);

        write_whole_file(whole_target_path, base, sizeof base);
        whole_extra_length = sizeof whole_extra_bytes;
        tz_test_in_use = whole_append_before_read;
        live_before = atomic_load(&tz_test_live_blocks);
        atomic_store(&tz_test_alloc_calls, 0);
        CHECK_STATUS(tsuzuri_os_read(&whole_out, 0, bytes(whole_target_path), (int64_t)strlen(whole_target_path)), 0);
        CHECK(tz_test_in_use == NULL);
        CHECK(whole_out.length == (int64_t)sizeof grown_large && memcmp(whole_out.data, grown_large, sizeof grown_large) == 0);
        CHECK(atomic_load(&tz_test_alloc_calls) == 3);
        tsuzuri_free(whole_out.data);
        CHECK(atomic_load(&tz_test_live_blocks) == live_before);

        stage = "whole_shrink";
        fprintf(stderr, "os_runtime: %s\n", stage);
        write_whole_file(whole_target_path, base, sizeof base);
        whole_truncate_length = 10;
        tz_test_in_use = whole_truncate_before_read;
        live_before = atomic_load(&tz_test_live_blocks);
        CHECK_STATUS(tsuzuri_os_read(&whole_out, 0, bytes(whole_target_path), (int64_t)strlen(whole_target_path)), 0);
        CHECK(tz_test_in_use == NULL);
        CHECK(whole_out.length == 10 && memcmp(whole_out.data, base, 10) == 0);
        tsuzuri_free(whole_out.data);
        CHECK(atomic_load(&tz_test_live_blocks) == live_before);

        stage = "whole_vanish";
        fprintf(stderr, "os_runtime: %s\n", stage);
        write_whole_file(whole_target_path, base, sizeof base);
        whole_truncate_length = 0;
        tz_test_in_use = whole_truncate_before_read;
        live_before = atomic_load(&tz_test_live_blocks);
        CHECK_STATUS(tsuzuri_os_read(&whole_out, 0, bytes(whole_target_path), (int64_t)strlen(whole_target_path)), 0);
        CHECK(tz_test_in_use == NULL);
        CHECK(whole_out.data == NULL && whole_out.length == 0);
        CHECK(atomic_load(&tz_test_live_blocks) == live_before);

#if !defined(_WIN32)
        CHECK(tz_test_io_largest == TZ_OS_IO_CHUNK);
        tz_test_io_limit = 0;
#endif
    }

#if !defined(_WIN32)
    stage = "descriptors";
    int again = dup(0);
    CHECK(again == lowest && close(again) == 0);
#endif
    printf("os_runtime: passed\n");
    return 0;
}
