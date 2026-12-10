// The file table of src/runtime/os.c on its own (G79): a File.close of a handle that another call is using.
// tests/os_api.rs builds this file with the host's clang and runs it with a scratch directory.
//
// The runtime resolves a handle and then asks the system to read or write. A close of the handle and an open of
// another file between the two used to give the descriptor number (Windows: the HANDLE value) of the closed
// file to the new one, and the call read or wrote the new file. The first stages put that close and open exactly
// there: os.c is compiled with `read` and `write` (`ReadFile` and `WriteFile`) replaced by functions that first
// run a step of the test. The last stage lets two threads meet by chance.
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
static ssize_t tz_test_read(int descriptor, void *data, size_t size) {
    tz_test_fire();
    return read(descriptor, data, size);
}
static ssize_t tz_test_write(int descriptor, const void *data, size_t size) {
    tz_test_fire();
    return write(descriptor, data, size);
}
#define read tz_test_read
#define write tz_test_write
#endif

#include "../src/runtime/os.c"

void *tsuzuri_alloc(int64_t size) {
    void *pointer = malloc((size_t)size);
    if (pointer == NULL) abort();
    return pointer;
}

void tsuzuri_free(void *pointer) {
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

static int64_t victim;
static int64_t other;

// What another thread does in the window: it closes the handle in use and opens another file for writing. The
// close succeeds, a later call with the handle is refused at once, and a second close finds nothing.
static void close_and_open_for_writing(void) {
    CHECK_STATUS(tsuzuri_os_write_slice(victim, bytes("in"), 2), 0);
    CHECK_STATUS(tsuzuri_os_close(victim), 0);
    other = open_file(1, "other.txt");
    CHECK_STATUS(tsuzuri_os_write_slice(victim, bytes("late"), 4), tz_os_bad_handle());
    CHECK_STATUS(tsuzuri_os_close(victim), tz_os_bad_handle());
}

static void close_and_open_for_reading(void) {
    CHECK_STATUS(tsuzuri_os_close(victim), 0);
    other = open_file(0, "other.txt");
    unsigned char byte;
    CHECK_STATUS(tsuzuri_os_read_into(victim, &byte, 1), -tz_os_bad_handle());
}

// The call that was in progress wrote the file it started with; the handle is closed afterwards, and the file
// opened in the window holds only what was written to it.
static void finish_writing(int64_t status) {
    CHECK(tz_test_in_use == NULL);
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
    CHECK(length == 6 && memcmp(data, "victim", 6) == 0);
    unsigned char rest[8];
    CHECK_STATUS(tsuzuri_os_read_into(victim, rest, 8), -tz_os_bad_handle());
    CHECK_STATUS(tsuzuri_os_read_into(other, rest, 8), 5);
    CHECK(memcmp(rest, "other", 5) == 0);
    CHECK_STATUS(tsuzuri_os_close(other), 0);
    CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);
}

#if defined(_WIN32)
typedef HANDLE test_thread;
#define TEST_THREAD_RESULT DWORD WINAPI
#else
typedef pthread_t test_thread;
#define TEST_THREAD_RESULT void *
#endif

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

int main(int argc, char **argv) {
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
#if defined(_WIN32)
    thread = CreateThread(NULL, 0, writer, NULL, 0, NULL);
    CHECK(thread != NULL);
#else
    CHECK(pthread_create(&thread, NULL, writer, NULL) == 0);
#endif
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
#if defined(_WIN32)
    CHECK(WaitForSingleObject(thread, INFINITE) == WAIT_OBJECT_0);
    CHECK(CloseHandle(thread));
#else
    CHECK(pthread_join(thread, NULL) == 0);
#endif
    fprintf(stderr, "os_runtime: threads: %lld writes reached the closing handle's file\n", (long long)atomic_load(&written));
    CHECK(tz_os_files == NULL && tz_os_files_open == 0 && tz_os_file_capacity == 0);

#if !defined(_WIN32)
    stage = "descriptors";
    int again = dup(0);
    CHECK(again == lowest && close(again) == 0);
#endif
    printf("os_runtime: passed\n");
    return 0;
}
