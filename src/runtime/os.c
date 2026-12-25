// Operating-system primitives of the standard File, Dir, Env, Time, Random, and Process modules
// (E08, W11). POSIX (macOS and Linux) and Windows (src/runtime/os-windows.h). The driver links this
// file when the program reaches Os.__*.
//
// Every function that returns bytes writes its descriptor first and on every path (NULL and 0
// on failure), and returns a status: 0 on success or (kind << 32) | (code & 0xffffffff) with
// kind 1 NotFound, 2 PermissionDenied, 3 AlreadyExists, 4 InvalidInput, 5 InvalidEncoding,
// 6 Interrupted, 7 Other. The feature macros must come before the first include.
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include <errno.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#if !defined(_WIN32)
#include <dirent.h>
#endif

#if defined(_WIN32)
#define TZ_OS_API
#else
#define TZ_OS_API __attribute__((weak, visibility("hidden")))
#endif

extern void *tsuzuri_alloc(int64_t size);
extern void tsuzuri_free(void *pointer);

struct tz_os_buffer {
    unsigned char *data;
    int64_t length;
};

/* The blocking-call hooks (TZ08): os.c, io.c, net.c and gpu.c call them around a call that may wait
 * for the OS, and the scheduler sets them when it starts (tzr_init), so that a tzroutine in such a
 * call lets sysmon give its P away. The parts of the runtime are one translation unit, so the first
 * part that has this block defines them; a program without tzroutines leaves them null. */
#ifndef TSUZURI_BLOCKING_HOOKS_DEFINED
#define TSUZURI_BLOCKING_HOOKS_DEFINED
#if defined(TZ_NO_BLOCKING_HOOKS)
#define TZ_BLOCKING_ENTER() ((void)0)
#define TZ_BLOCKING_EXIT() ((void)0)
#else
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
#endif

/* The tzroutine runtime (src/runtime/tzroutine.c, TZ05) sets this when it starts: on a tzroutine
 * it waits without stopping the thread and returns 1. Both files define it when both are used. */
#ifndef TSUZURI_OS_SLEEP_HOOK_DEFINED
#define TSUZURI_OS_SLEEP_HOOK_DEFINED
#if defined(_WIN32)
__attribute__((selectany)) int32_t (*_Atomic tsuzuri_os_sleep_hook)(int64_t) = 0;
#else
__attribute__((weak, visibility("hidden"))) int32_t (*_Atomic tsuzuri_os_sleep_hook)(int64_t);
#endif
#endif

enum {
    TZ_OS_NOT_FOUND = 1,
    TZ_OS_PERMISSION_DENIED = 2,
    TZ_OS_ALREADY_EXISTS = 3,
    TZ_OS_INVALID_INPUT = 4,
    TZ_OS_INVALID_ENCODING = 5,
    TZ_OS_INTERRUPTED = 6,
    TZ_OS_OTHER = 7,
};

#define TZ_OS_MAX_RANDOM (INT64_C(1) << 30)
#define TZ_OS_MAX_CURRENT_DIR (1024 * 1024)
#define TZ_OS_MAX_CAPTURE (INT64_C(1) << 30)

static int64_t tz_os_status(int kind, int code) {
    return ((int64_t)kind << 32) | (int64_t)(uint32_t)code;
}

static int64_t tz_os_invalid_input(void) {
    return tz_os_status(TZ_OS_INVALID_INPUT, 0);
}

static void tz_os_clear(struct tz_os_buffer *output) {
    output->data = NULL;
    output->length = 0;
}

// Copies `length` bytes into a buffer the caller of the descriptor owns.
static int64_t tz_os_deliver(struct tz_os_buffer *output, const unsigned char *bytes, size_t length) {
    tz_os_clear(output);
    if (length == 0) return 0;
    if (length > (size_t)INT64_MAX) return tz_os_status(TZ_OS_OTHER, ENOMEM);
    unsigned char *copy = tsuzuri_alloc((int64_t)length);
    memcpy(copy, bytes, length);
    output->data = copy;
    output->length = (int64_t)length;
    return 0;
}

// A NUL-terminated copy of a path or name; NULL with *status set when it holds a NUL byte.
static char *tz_os_name(const unsigned char *bytes, int64_t length, int64_t *status) {
    if (length < 0 || (uint64_t)length >= (uint64_t)SIZE_MAX || (length > 0 && memchr(bytes, 0, (size_t)length) != NULL)) {
        *status = tz_os_invalid_input();
        return NULL;
    }
    char *name = malloc((size_t)length + 1);
    if (name == NULL) {
        *status = tz_os_status(TZ_OS_OTHER, ENOMEM);
        return NULL;
    }
    if (length > 0) memcpy(name, bytes, (size_t)length);
    name[length] = '\0';
    return name;
}

static int tz_os_compare_names(const void *left, const void *right) {
    const char *first = *(const char *const *)left;
    const char *second = *(const char *const *)right;
    size_t first_length = strlen(first);
    size_t second_length = strlen(second);
    int order = memcmp(first, second, first_length < second_length ? first_length : second_length);
    if (order != 0) return order;
    return first_length < second_length ? -1 : first_length > second_length ? 1 : 0;
}

static void tz_os_put_i64(unsigned char *at, int64_t value) {
    for (int index = 0; index < 8; index++) at[index] = (unsigned char)((uint64_t)value >> (8 * index));
}

#if defined(_WIN32)
#include "os-windows.h"
#else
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
#define TZ_OS_ENVIRON (*_NSGetEnviron())
#else
extern char **environ;
#define TZ_OS_ENVIRON environ
#endif

/* GA23: the most bytes that one read(2) or write(2) of a whole-file read, a whole-file write or a handle
 * write asks for. macOS fails a request above INT_MAX with EINVAL and moves nothing; Linux moves at most
 * 0x7ffff000 bytes at once. 1 GiB is what os-windows.h and net.c use. tests/os_runtime.c makes it smaller. */
#ifndef TZ_OS_IO_CHUNK
#define TZ_OS_IO_CHUNK ((size_t)1 << 30)
#endif
_Static_assert(TZ_OS_IO_CHUNK > 0 && TZ_OS_IO_CHUNK <= (size_t)0x7fffffff, "one request fits every host");

/* GA28: grows the block `old` of `old_size` bytes to `new_size` bytes, more than `old_size`, as realloc does: NULL on
 * failure, with `old` kept. The C library of macOS keeps the pages of a large block that realloc grew in place to
 * about twice its size after free and never reuses them, so a block of 1 MiB or more moves by malloc, memcpy and free
 * there (the doubling buffers below). */
static void *tz_os_grow(void *old, size_t old_size, size_t new_size) {
#if defined(__APPLE__)
    if (old != NULL && old_size >= ((size_t)1 << 20)) {
        void *fresh = malloc(new_size);
        if (fresh != NULL) {
            memcpy(fresh, old, old_size);
            free(old);
        }
        return fresh;
    }
#endif
    return realloc(old, new_size);
}

static int64_t tz_os_error(int error) {
    int kind;
    switch (error) {
    case ENOENT:
    case ENOTDIR:
        kind = TZ_OS_NOT_FOUND;
        break;
    case EACCES:
    case EPERM:
    case EROFS:
        kind = TZ_OS_PERMISSION_DENIED;
        break;
    case EEXIST:
        kind = TZ_OS_ALREADY_EXISTS;
        break;
    case EINVAL:
    case ENAMETOOLONG:
    case EISDIR:
        kind = TZ_OS_INVALID_INPUT;
        break;
    case EILSEQ:
        kind = TZ_OS_INVALID_ENCODING;
        break;
    case EINTR:
        kind = TZ_OS_INTERRUPTED;
        break;
    default:
        kind = TZ_OS_OTHER;
        break;
    }
    return tz_os_status(kind, error);
}

static int tz_os_open(const char *name, int flags) {
    for (;;) {
        int descriptor = open(name, flags | O_CLOEXEC, 0666);
        if (descriptor >= 0 || errno != EINTR) return descriptor;
    }
}

// PM23: a regular file of `size` bytes, read straight into the block that the caller will own.
// A read asks for at most TZ_OS_IO_CHUNK (GA23), as the loop of tz_os_read_file does.
static int64_t tz_os_read_regular(struct tz_os_buffer *output, int descriptor, size_t size) {
    size_t capacity = size, length = 0;
    unsigned char *buffer = tsuzuri_alloc((int64_t)capacity); /* a failure traps (D4) */
    int64_t status = 0;
    for (;;) {
        if (length == capacity) {
            unsigned char probe; /* one byte: @tsuzuri_os_read has 4,096 B of stack (PM13) */
            ssize_t extra = read(descriptor, &probe, 1);
            if (extra < 0) {
                if (errno == EINTR) continue;
                status = tz_os_error(errno);
                break;
            }
            if (extra == 0) break; /* the end that fstat reported */
            if (capacity > (size_t)INT64_MAX / 2) {
                status = tz_os_status(TZ_OS_OTHER, EFBIG);
                break;
            }
            /* The file grew after fstat: a new block, as io.c and os-wasi.c grow theirs. */
            unsigned char *larger = tsuzuri_alloc((int64_t)(capacity * 2));
            memcpy(larger, buffer, length);
            tsuzuri_free(buffer);
            buffer = larger;
            capacity *= 2;
            buffer[length++] = probe;
            continue;
        }
        size_t request = capacity - length;
        if (request > TZ_OS_IO_CHUNK) request = TZ_OS_IO_CHUNK;
        ssize_t count = read(descriptor, buffer + length, request);
        if (count < 0) {
            if (errno == EINTR) continue;
            status = tz_os_error(errno);
            break;
        }
        if (count == 0) break; /* the file shrank after fstat: keep the block (D3) */
        length += (size_t)count;
    }
    close(descriptor);
    if (status != 0 || length == 0) {
        tsuzuri_free(buffer); /* the output stays NULL and 0 (tz_os_read_now cleared it) */
        return status;
    }
    output->data = buffer;
    output->length = (int64_t)length;
    return 0;
}

static int64_t tz_os_read_file(struct tz_os_buffer *output, const char *name) {
    int descriptor = tz_os_open(name, O_RDONLY);
    if (descriptor < 0) return tz_os_error(errno);
    struct stat information;
    if (fstat(descriptor, &information) != 0) {
        int error = errno;
        close(descriptor);
        return tz_os_error(error);
    }
    if (S_ISDIR(information.st_mode)) {
        close(descriptor);
        return tz_os_error(EISDIR);
    }
    if (S_ISREG(information.st_mode) && information.st_size > 0) {
        return tz_os_read_regular(output, descriptor, (size_t)information.st_size);
    }
    size_t capacity = information.st_size > 0 && (uint64_t)information.st_size < (uint64_t)SIZE_MAX / 2
        ? (size_t)information.st_size + 1
        : 4096;
    size_t length = 0;
    unsigned char *buffer = malloc(capacity);
    if (buffer == NULL) {
        close(descriptor);
        return tz_os_status(TZ_OS_OTHER, ENOMEM);
    }
    for (;;) {
        if (length == capacity) {
            if (capacity > (size_t)INT64_MAX / 2) {
                free(buffer);
                close(descriptor);
                return tz_os_status(TZ_OS_OTHER, EFBIG);
            }
            unsigned char *larger = tz_os_grow(buffer, capacity, capacity * 2);
            if (larger == NULL) {
                free(buffer);
                close(descriptor);
                return tz_os_status(TZ_OS_OTHER, ENOMEM);
            }
            buffer = larger;
            capacity *= 2;
        }
        size_t request = capacity - length;
        if (request > TZ_OS_IO_CHUNK) request = TZ_OS_IO_CHUNK;
        ssize_t count = read(descriptor, buffer + length, request);
        if (count < 0) {
            if (errno == EINTR) continue;
            int error = errno;
            free(buffer);
            close(descriptor);
            return tz_os_error(error);
        }
        if (count == 0) break;
        length += (size_t)count;
    }
    close(descriptor);
    int64_t status = tz_os_deliver(output, buffer, length);
    free(buffer);
    return status;
}

// Lists the entries of a directory except "." and "..", sorted by their bytes, each followed by a NUL.
static int64_t tz_os_list_directory(struct tz_os_buffer *output, const char *name) {
    DIR *directory = opendir(name);
    if (directory == NULL) return tz_os_error(errno);
    char **names = NULL;
    size_t count = 0, capacity = 0, total = 0;
    int64_t status = 0;
    for (;;) {
        errno = 0;
        struct dirent *entry = readdir(directory);
        if (entry == NULL) {
            if (errno != 0) status = tz_os_error(errno);
            break;
        }
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) continue;
        if (count == capacity) {
            size_t next = capacity == 0 ? 16 : capacity * 2;
            char **larger = realloc(names, next * sizeof(char *));
            if (larger == NULL) {
                status = tz_os_status(TZ_OS_OTHER, ENOMEM);
                break;
            }
            names = larger;
            capacity = next;
        }
        char *copy = strdup(entry->d_name);
        if (copy == NULL) {
            status = tz_os_status(TZ_OS_OTHER, ENOMEM);
            break;
        }
        names[count++] = copy;
        total += strlen(copy) + 1;
    }
    closedir(directory);
    if (status == 0) {
        qsort(names, count, sizeof(char *), tz_os_compare_names);
        unsigned char *joined = total == 0 ? NULL : malloc(total);
        if (total != 0 && joined == NULL) {
            status = tz_os_status(TZ_OS_OTHER, ENOMEM);
        } else {
            size_t offset = 0;
            for (size_t index = 0; index < count; index++) {
                size_t length = strlen(names[index]) + 1;
                memcpy(joined + offset, names[index], length);
                offset += length;
            }
            status = tz_os_deliver(output, joined, total);
            free(joined);
        }
    }
    for (size_t index = 0; index < count; index++) free(names[index]);
    free(names);
    return status;
}

static int64_t tz_os_current_directory(struct tz_os_buffer *output) {
    size_t capacity = 4096;
    for (;;) {
        char *buffer = malloc(capacity);
        if (buffer == NULL) return tz_os_status(TZ_OS_OTHER, ENOMEM);
        if (getcwd(buffer, capacity) != NULL) {
            int64_t status = tz_os_deliver(output, (const unsigned char *)buffer, strlen(buffer));
            free(buffer);
            return status;
        }
        int error = errno;
        free(buffer);
        if (error != ERANGE) return tz_os_error(error);
        if (capacity >= TZ_OS_MAX_CURRENT_DIR) return tz_os_status(TZ_OS_OTHER, ERANGE);
        capacity *= 2;
    }
}

// The 24 bytes of File.stat: the kind (0 file, 1 directory, 2 symbolic link, 3 other), then the size
// and the modification time in Unix nanoseconds, both little endian. `follow` selects stat over lstat.
static int64_t tz_os_stat(struct tz_os_buffer *output, const char *name, int follow) {
    struct stat information;
    if ((follow ? stat(name, &information) : lstat(name, &information)) != 0) return tz_os_error(errno);
    unsigned char record[24];
    memset(record, 0, sizeof record);
    record[0] = S_ISREG(information.st_mode) ? 0 : S_ISDIR(information.st_mode) ? 1 : S_ISLNK(information.st_mode) ? 2 : 3;
    tz_os_put_i64(record + 8, (int64_t)information.st_size);
#if defined(__APPLE__)
    struct timespec modified = information.st_mtimespec;
#else
    struct timespec modified = information.st_mtim;
#endif
    int64_t nanoseconds;
    if (__builtin_mul_overflow((int64_t)modified.tv_sec, INT64_C(1000000000), &nanoseconds) || __builtin_add_overflow(nanoseconds, (int64_t)modified.tv_nsec, &nanoseconds)) {
        // Beyond the year 2262 or before 1677 the time is clamped to what an i64 holds.
        nanoseconds = modified.tv_sec < 0 ? INT64_MIN : INT64_MAX;
    }
    tz_os_put_i64(record + 16, nanoseconds);
    return tz_os_deliver(output, record, sizeof record);
}

static int64_t tz_os_environment(struct tz_os_buffer *output, const char *name) {
    if (name[0] == '\0' || strchr(name, '=') != NULL) return tz_os_invalid_input();
    const char *value = getenv(name);
    if (value == NULL) return tz_os_status(TZ_OS_NOT_FOUND, 0);
    return tz_os_deliver(output, (const unsigned char *)value, strlen(value));
}

// op 0 reads a file, 1 lists a directory, 2 returns the working directory (the path is ignored),
// 3 reads an environment variable (a missing one is kind 1 with code 0), and 4 and 5 describe a
// path, following a symbolic link (4) or not (5).
static int64_t tz_os_read_now(struct tz_os_buffer *output, int32_t operation, const unsigned char *path, int64_t length) {
    tz_os_clear(output);
    if (operation == 2) return tz_os_current_directory(output);
    int64_t status = 0;
    char *name = tz_os_name(path, length, &status);
    if (name == NULL) return status;
    switch (operation) {
    case 0:
        status = tz_os_read_file(output, name);
        break;
    case 1:
        status = tz_os_list_directory(output, name);
        break;
    case 3:
        status = tz_os_environment(output, name);
        break;
    case 4:
    case 5:
        status = tz_os_stat(output, name, operation == 4);
        break;
    default:
        status = tz_os_invalid_input();
        break;
    }
    free(name);
    return status;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_read(struct tz_os_buffer *output, int32_t operation, const unsigned char *path, int64_t length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_read_now(output, operation, path, length);
    TZ_BLOCKING_EXIT();
    return status;
}

static int tz_os_argument_count = 0;
static char **tz_os_arguments = NULL;

TZ_OS_API void tsuzuri_os_set_args(int32_t count, char **arguments) {
    tz_os_argument_count = count;
    tz_os_arguments = arguments;
}

// The arguments after the program name, each followed by a NUL. Without a saved argv it is empty.
TZ_OS_API int64_t tsuzuri_os_args(struct tz_os_buffer *output) {
    tz_os_clear(output);
    size_t total = 0;
    for (int index = 1; index < tz_os_argument_count; index++) total += strlen(tz_os_arguments[index]) + 1;
    if (total == 0) return 0;
    unsigned char *joined = malloc(total);
    if (joined == NULL) return tz_os_status(TZ_OS_OTHER, ENOMEM);
    size_t offset = 0;
    for (int index = 1; index < tz_os_argument_count; index++) {
        size_t length = strlen(tz_os_arguments[index]) + 1;
        memcpy(joined + offset, tz_os_arguments[index], length);
        offset += length;
    }
    int64_t status = tz_os_deliver(output, joined, total);
    free(joined);
    return status;
}

static int64_t tz_os_write_fd_all(int descriptor, const unsigned char *data, int64_t data_length, int silent);

static int64_t tz_os_write_file(const char *name, int flags, const unsigned char *data, int64_t length) {
    int descriptor = tz_os_open(name, flags);
    if (descriptor < 0) return tz_os_error(errno);
    int64_t status = 0;
    if (length > 0) {
        int silent = 0;
#if defined(__APPLE__)
        silent = fcntl(descriptor, F_SETNOSIGPIPE, 1) == 0;
#else
        struct stat information;
        if (fstat(descriptor, &information) == 0) {
            silent = !S_ISFIFO(information.st_mode) && !S_ISSOCK(information.st_mode);
        }
#endif
        status = tz_os_write_fd_all(descriptor, data, length, silent);
    }
    // After EINTR the descriptor state is unspecified, and retrying could close another one.
    if (close(descriptor) != 0 && errno != EINTR && status == 0) status = tz_os_error(errno);
    return status;
}

// op 0 creates or truncates and writes, 1 creates or appends, 2 makes a directory (parents are
// not created), 3 removes an empty directory, and 4 unlinks a file or a symbolic link.
static int64_t tz_os_write_now(int32_t operation, const unsigned char *path, int64_t path_length, const unsigned char *data, int64_t data_length) {
    int64_t status = 0;
    char *name = tz_os_name(path, path_length, &status);
    if (name == NULL) return status;
    switch (operation) {
    case 0:
        status = tz_os_write_file(name, O_WRONLY | O_CREAT | O_TRUNC, data, data_length);
        break;
    case 1:
        status = tz_os_write_file(name, O_WRONLY | O_CREAT | O_APPEND, data, data_length);
        break;
    case 2:
        status = mkdir(name, 0777) == 0 ? 0 : tz_os_error(errno);
        break;
    case 3:
        status = rmdir(name) == 0 ? 0 : tz_os_error(errno);
        break;
    case 4:
        status = unlink(name) == 0 ? 0 : tz_os_error(errno);
        break;
    default:
        status = tz_os_invalid_input();
        break;
    }
    free(name);
    return status;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_write(int32_t operation, const unsigned char *path, int64_t path_length, const unsigned char *data, int64_t data_length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_write_now(operation, path, path_length, data, data_length);
    TZ_BLOCKING_EXIT();
    return status;
}

// Open files (File.Handle). A handle is (generation << 32) | (slot + 1). Every open file gets a
// generation that is never used again, so a closed or stale handle is rejected instead of reaching
// whichever file now has the same descriptor number. The table is freed when no file is open.
//
// G79: `uses` counts the calls that are reading or writing the descriptor now. A close while it is not 0 takes
// the handle away at once (generation 0) and leaves the descriptor open until the last of those calls has ended,
// so the system cannot give its number to another file while a call still holds it. Such a slot (generation 0,
// `uses` not 0) is neither open nor free: no handle finds it, no open takes it, and it keeps the table alive.
//
// G82: the calls on a regular file end, so its close waits for them, as one more user of the slot, closes the
// descriptor itself, and says what the system said of that. A read of anything else (a pipe, a terminal) may
// never end: its close returns at once, and the last of the calls closes the descriptor.
struct tz_os_file {
    int descriptor;
    int64_t generation;
    int readable;
    int writable;
    int regular;
    int silent;
    uint32_t uses;
};

// The table is shared by the threads that run tzroutines, which may open, use and close files at
// once (TZ08: one that waits in a call gives its P to another), so it changes under a lock; a call
// takes what it needs under the lock and waits for the system outside it. `tz_os_files_open` counts the
// slots that are not free: the open files and the closed ones that a call still uses.
// PM22: mutable static-storage variables in C runtimes stay zero-initialized (no __DATA,__data).
// Darwin's PTHREAD_MUTEX_INITIALIZER / PTHREAD_COND_INITIALIZER carry non-zero signatures, so the
// mutex and cond are initialized once on first use via tz_once.
#ifndef TZ_ONCE_DEFINED
#define TZ_ONCE_DEFINED
#include <sched.h>
#include <stdatomic.h>
typedef _Atomic uint32_t tz_once_t;
static void tz_once(tz_once_t *state, void (*init)(void)) {
    if (atomic_load_explicit(state, memory_order_acquire) == 2u) return;
    uint32_t expected = 0u;
    if (atomic_compare_exchange_strong_explicit(state, &expected, 1u, memory_order_acq_rel, memory_order_acquire)) {
        init();
        atomic_store_explicit(state, 2u, memory_order_release);
        return;
    }
    while (atomic_load_explicit(state, memory_order_acquire) != 2u) {
        sched_yield();
    }
}
#endif

static struct tz_os_file *tz_os_files = NULL;
static size_t tz_os_file_capacity = 0;
static size_t tz_os_files_open = 0;
static int64_t tz_os_generation = 0;
static pthread_mutex_t tz_os_files_lock;
// The close of a regular file waits here for the calls that use it (the table's lock held).
static pthread_cond_t tz_os_file_idle;
static tz_once_t tz_os_files_ready;

static void tz_os_files_init(void) {
    if (pthread_mutex_init(&tz_os_files_lock, NULL) != 0) abort();
    if (pthread_cond_init(&tz_os_file_idle, NULL) != 0) abort();
}

static void tz_os_files_enter(void) {
    tz_once(&tz_os_files_ready, tz_os_files_init);
    if (pthread_mutex_lock(&tz_os_files_lock) != 0) abort();
}

// The entry of `handle`, or NULL (the table's lock held).
static struct tz_os_file *tz_os_file_of(int64_t handle) {
    if (handle <= 0) return NULL;
    uint64_t slot = (uint64_t)handle & UINT64_C(0xffffffff);
    int64_t generation = handle >> 32;
    if (slot == 0 || slot > tz_os_file_capacity) return NULL;
    struct tz_os_file *file = &tz_os_files[slot - 1];
    return file->generation == generation && generation != 0 ? file : NULL;
}

static int64_t tz_os_bad_handle(void) {
    return tz_os_status(TZ_OS_INVALID_INPUT, EBADF);
}

// op 0 opens for reading, 1 creates or truncates for writing, 2 creates or appends, and 3 creates a
// new file and fails when it exists. A failure returns the negated status.
static int64_t tz_os_open_now(int32_t mode, const unsigned char *path, int64_t length) {
    int64_t status = 0;
    char *name = tz_os_name(path, length, &status);
    if (name == NULL) return -status;
    int flags = 0, readable = 0, writable = 1;
    switch (mode) {
    case 0:
        flags = O_RDONLY;
        readable = 1;
        writable = 0;
        break;
    case 1:
        flags = O_WRONLY | O_CREAT | O_TRUNC;
        break;
    case 2:
        flags = O_WRONLY | O_CREAT | O_APPEND;
        break;
    case 3:
        flags = O_WRONLY | O_CREAT | O_EXCL;
        break;
    default:
        free(name);
        return -tz_os_invalid_input();
    }
    int descriptor = tz_os_open(name, flags);
    free(name);
    if (descriptor < 0) return -tz_os_error(errno);
    struct stat information;
    if (fstat(descriptor, &information) != 0 || S_ISDIR(information.st_mode)) {
        int error = S_ISDIR(information.st_mode) ? EISDIR : errno;
        close(descriptor);
        return -tz_os_error(error);
    }
    tz_os_files_enter();
    int64_t failure = 0;
    if (tz_os_generation >= INT32_MAX) failure = tz_os_status(TZ_OS_OTHER, EOVERFLOW);
    size_t slot = 0;
    while (failure == 0 && slot < tz_os_file_capacity && (tz_os_files[slot].generation != 0 || tz_os_files[slot].uses != 0)) slot++;
    if (failure == 0 && slot == tz_os_file_capacity) {
        size_t next = tz_os_file_capacity == 0 ? 8 : tz_os_file_capacity * 2;
        struct tz_os_file *larger = next > UINT32_MAX ? NULL : realloc(tz_os_files, next * sizeof(struct tz_os_file));
        if (larger == NULL) {
            failure = tz_os_status(TZ_OS_OTHER, next > UINT32_MAX ? EMFILE : ENOMEM);
        } else {
            for (size_t index = tz_os_file_capacity; index < next; index++) {
                larger[index].generation = 0;
                larger[index].uses = 0;
            }
            tz_os_files = larger;
            tz_os_file_capacity = next;
        }
    }
    int64_t handle = 0;
    if (failure == 0) {
        int silent = !S_ISFIFO(information.st_mode) && !S_ISSOCK(information.st_mode);
#if defined(__APPLE__)
        if (!silent && writable) silent = fcntl(descriptor, F_SETNOSIGPIPE, 1) == 0;
#endif
        struct tz_os_file *file = &tz_os_files[slot];
        file->descriptor = descriptor;
        file->generation = ++tz_os_generation;
        file->readable = readable;
        file->writable = writable;
        file->regular = S_ISREG(information.st_mode);
        file->silent = silent;
        file->uses = 0;
        tz_os_files_open++;
        handle = (file->generation << 32) | (int64_t)(slot + 1);
    }
    pthread_mutex_unlock(&tz_os_files_lock);
    if (failure != 0) {
        close(descriptor);
        return -failure;
    }
    return handle;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_open(int32_t mode, const unsigned char *path, int64_t length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_open_now(mode, path, length);
    TZ_BLOCKING_EXIT();
    return status;
}

// Reserved standard-stream handle ids (E27). User-opened handles are strictly positive
// `(generation << 32) | (slot + 1)`, so these never collide and `tz_os_close_now` rejects them.
#define TZ_OS_HANDLE_STDIN (-1)
#define TZ_OS_HANDLE_STDOUT (-2)
#define TZ_OS_HANDLE_STDERR (-3)

static int tz_os_is_std_handle(int64_t handle) {
    return handle == TZ_OS_HANDLE_STDIN || handle == TZ_OS_HANDLE_STDOUT || handle == TZ_OS_HANDLE_STDERR;
}

static int tz_os_std_absent(int descriptor) {
#if defined(TZ_STD_RESERVE)
    if (descriptor >= 0 && descriptor <= 2 && (tz_std_absent & (1 << descriptor))) {
        errno = EBADF;
        return 1;
    }
#endif
    return fcntl(descriptor, F_GETFD) < 0;
}

// The slot of a closed file is free again (the table's lock held).
static void tz_os_file_vacate(void) {
    if (--tz_os_files_open == 0) {
        free(tz_os_files);
        tz_os_files = NULL;
        tz_os_file_capacity = 0;
    }
}

// Resolves a user-opened or reserved standard-stream handle into `*out` and, for a user-opened one, counts
// the caller as a user of the descriptor until tz_os_release_file (G79).
static int tz_os_resolve_file(int64_t handle, struct tz_os_file *out) {
    if (handle == TZ_OS_HANDLE_STDIN) {
        out->descriptor = STDIN_FILENO;
        out->generation = 0;
        out->readable = 1;
        out->writable = 0;
        out->silent = 0;
        return 1;
    }
    if (handle == TZ_OS_HANDLE_STDOUT) {
        out->descriptor = STDOUT_FILENO;
        out->generation = 0;
        out->readable = 0;
        out->writable = 1;
        out->silent = 0;
        return 1;
    }
    if (handle == TZ_OS_HANDLE_STDERR) {
        out->descriptor = STDERR_FILENO;
        out->generation = 0;
        out->readable = 0;
        out->writable = 1;
        out->silent = 0;
        return 1;
    }
    tz_os_files_enter();
    struct tz_os_file *entry = tz_os_file_of(handle);
    if (entry != NULL) {
        *out = *entry;
        entry->uses++;
    }
    pthread_mutex_unlock(&tz_os_files_lock);
    return entry != NULL;
}

// Ends the use that tz_os_resolve_file counted for `handle`. The slot cannot have another file meanwhile, so the
// slot number of the handle still names it. The last user of a regular file that was closed meanwhile wakes the
// close, which is the user that is left (G82). The last user of another kind of file closes the descriptor; what
// the system says of that close has no call to go to (the File.close returned before it).
static void tz_os_release_file(int64_t handle) {
    if (tz_os_is_std_handle(handle)) return;
    tz_os_files_enter();
    struct tz_os_file *file = &tz_os_files[((uint64_t)handle & UINT64_C(0xffffffff)) - 1];
    int descriptor = -1;
    if (--file->uses == 0 && file->generation == 0) {
        descriptor = file->descriptor;
        tz_os_file_vacate();
    } else if (file->uses == 1 && file->generation == 0 && file->regular) {
        pthread_cond_broadcast(&tz_os_file_idle);
    }
    pthread_mutex_unlock(&tz_os_files_lock);
    if (descriptor >= 0) close(descriptor);
}

struct tz_os_sigpipe_guard {
    sigset_t pipe_mask;
    sigset_t previous_mask;
    int blocked;
    int had_pending;
};

static void tz_os_sigpipe_enter(struct tz_os_sigpipe_guard *guard) {
    sigemptyset(&guard->pipe_mask);
    sigaddset(&guard->pipe_mask, SIGPIPE);
    guard->blocked = pthread_sigmask(SIG_BLOCK, &guard->pipe_mask, &guard->previous_mask) == 0;
    guard->had_pending = 0;
    if (guard->blocked && sigismember(&guard->previous_mask, SIGPIPE) == 1) {
        sigset_t pending_before;
        sigemptyset(&pending_before);
        guard->had_pending = sigpending(&pending_before) == 0 && sigismember(&pending_before, SIGPIPE) == 1;
    }
}

static void tz_os_sigpipe_leave(const struct tz_os_sigpipe_guard *guard, int write_errno) {
    if (!guard->blocked) return;
    if (write_errno == EPIPE && !guard->had_pending) {
#if defined(__linux__)
        struct timespec zero = { 0, 0 };
        while (sigtimedwait(&guard->pipe_mask, NULL, &zero) < 0 && errno == EINTR) {}
#else
        sigset_t pending_after;
        sigemptyset(&pending_after);
        if (sigpending(&pending_after) == 0 && sigismember(&pending_after, SIGPIPE) == 1) {
            int received = 0;
            sigwait(&guard->pipe_mask, &received);
        }
#endif
    }
    pthread_sigmask(SIG_SETMASK, &guard->previous_mask, NULL);
}

#if defined(__APPLE__)
// GC99: on multi-threaded macOS, SIGPIPE from writing to a pipe or FIFO is delivered process-wide,
// so concurrent writes to stdout/stderr share one count under tz_os_files_lock and toggle F_SETNOSIGPIPE.
// Zero-initialized to stay in __DATA,__bss (PM22).
static int64_t tz_os_quiet_writes;
static unsigned char tz_os_quiet_plain[2]; // Observed without F_SETNOSIGPIPE on first check.
static unsigned char tz_os_quiet_set[2];   // Descriptors 1 and 2 currently set by this process.

// Returns 1 when a peer-closed socket refuses F_SETNOSIGPIPE with EINVAL: skip write and
// tz_os_quiet_end and report EPIPE instead of triggering a process-wide SIGPIPE.
static int tz_os_quiet_begin(int index) {
    int gone = 0;
    tz_os_files_enter();
    if (!tz_os_quiet_set[index]) {
        if (!tz_os_quiet_plain[index]) tz_os_quiet_plain[index] = fcntl(index + 1, F_GETNOSIGPIPE) == 0;
        if (tz_os_quiet_plain[index]) {
            if (fcntl(index + 1, F_SETNOSIGPIPE, 1) == 0) tz_os_quiet_set[index] = 1;
            else gone = errno == EINVAL;
        }
    }
    if (!gone) tz_os_quiet_writes++;
    pthread_mutex_unlock(&tz_os_files_lock);
    return gone;
}

static void tz_os_quiet_end(void) {
    tz_os_files_enter();
    if (--tz_os_quiet_writes == 0) {
        for (int index = 0; index < 2; index++) {
            if (tz_os_quiet_set[index]) fcntl(index + 1, F_SETNOSIGPIPE, 0);
            tz_os_quiet_set[index] = 0;
        }
    }
    pthread_mutex_unlock(&tz_os_files_lock);
}
#endif

static int64_t tz_os_write_fd_all(int descriptor, const unsigned char *data, int64_t data_length, int silent) {
    if (data_length <= 0) return 0;
    if (silent) {
        int64_t offset = 0;
        while (offset < data_length) {
            size_t request = (size_t)(data_length - offset);
            if (request > TZ_OS_IO_CHUNK) request = TZ_OS_IO_CHUNK;
            ssize_t count_written = write(descriptor, data + offset, request);
            if (count_written < 0) {
                if (errno == EINTR) continue;
                return tz_os_error(errno);
            }
            if (count_written == 0) return tz_os_status(TZ_OS_OTHER, EIO);
            offset += count_written;
        }
        return 0;
    }
#if defined(__APPLE__)
    if ((descriptor == STDOUT_FILENO || descriptor == STDERR_FILENO) && pthread_is_threaded_np() != 0) {
        if (tz_os_quiet_begin(descriptor - 1)) return tz_os_error(EPIPE);
        int64_t status = tz_os_write_fd_all(descriptor, data, data_length, 1);
        tz_os_quiet_end();
        return status;
    }
#endif
    // E27: writing to a closed pipe must return Result.Error (EPIPE) without changing the
    // process-wide SIGPIPE disposition (which would race with user or host handlers).
    struct tz_os_sigpipe_guard sigpipe_guard;
    tz_os_sigpipe_enter(&sigpipe_guard);
    int64_t status = 0;
    int64_t offset = 0;
    int write_errno = 0;
    while (offset < data_length) {
        size_t request = (size_t)(data_length - offset);
        if (request > TZ_OS_IO_CHUNK) request = TZ_OS_IO_CHUNK;
        ssize_t count_written = write(descriptor, data + offset, request);
        if (count_written < 0) {
            if (errno == EINTR) continue;
            write_errno = errno;
            status = tz_os_error(write_errno);
            break;
        }
        if (count_written == 0) {
            status = tz_os_status(TZ_OS_OTHER, EIO);
            break;
        }
        offset += count_written;
    }
    tz_os_sigpipe_leave(&sigpipe_guard, write_errno);
    return status;
}

// op 0 reads up to `count` bytes (none at the end of the file), 1 writes `data` completely, and
// 2 flushes, which only checks the handle because nothing is buffered.
static int64_t tz_os_handle_file(struct tz_os_buffer *output, int32_t operation, int64_t handle, const struct tz_os_file *file, int64_t count, const unsigned char *data, int64_t data_length) {
    switch (operation) {
    case 0: {
        if (!file->readable) return tz_os_bad_handle();
        if (count < 0 || count > TZ_OS_MAX_RANDOM) return tz_os_invalid_input();
        if (count == 0) return 0;
        unsigned char *bytes = tsuzuri_alloc(count);
        for (;;) {
            ssize_t received = read(file->descriptor, bytes, (size_t)count);
            if (received < 0) {
                if (errno == EINTR) continue;
                int error = errno;
                tsuzuri_free(bytes);
                return tz_os_error(error);
            }
            if (received == 0) {
                tsuzuri_free(bytes);
                return 0;
            }
            output->data = bytes;
            output->length = (int64_t)received;
            return 0;
        }
    }
    case 1: {
        if (!file->writable) return tz_os_bad_handle();
        if (data_length == 0 && tz_os_is_std_handle(handle) && tz_os_std_absent(file->descriptor)) {
            return tz_os_error(errno);
        }
        return tz_os_write_fd_all(file->descriptor, data, data_length, file->silent);
    }
    case 2:
        if (tz_os_is_std_handle(handle) && tz_os_std_absent(file->descriptor)) {
            return tz_os_error(errno);
        }
        return 0;
    default:
        return tz_os_invalid_input();
    }
}

static int64_t tz_os_handle_now(struct tz_os_buffer *output, int32_t operation, int64_t handle, int64_t count, const unsigned char *data, int64_t data_length) {
    tz_os_clear(output);
    struct tz_os_file file;
    if (!tz_os_resolve_file(handle, &file)) return tz_os_bad_handle();
    int64_t status = tz_os_handle_file(output, operation, handle, &file, count, data, data_length);
    tz_os_release_file(handle);
    return status;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_handle(struct tz_os_buffer *output, int32_t operation, int64_t handle, int64_t count, const unsigned char *data, int64_t data_length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_handle_now(output, operation, handle, count, data, data_length);
    TZ_BLOCKING_EXIT();
    return status;
}

// E27: reads directly into caller-owned storage with zero heap allocation and zero extra copies.
// Returns bytes read (0 at EOF) or the negated error status.
static int64_t tz_os_read_into_file(const struct tz_os_file *file, unsigned char *data, int64_t data_length) {
    if (!file->readable) return -tz_os_bad_handle();
    if (data_length <= 0 || data_length > TZ_OS_MAX_RANDOM) return -tz_os_invalid_input();
    for (;;) {
        ssize_t received = read(file->descriptor, data, (size_t)data_length);
        if (received < 0) {
            if (errno == EINTR) continue;
            return -tz_os_error(errno);
        }
        return (int64_t)received;
    }
}

static int64_t tz_os_read_into_now(int64_t handle, unsigned char *data, int64_t data_length) {
    struct tz_os_file file;
    if (!tz_os_resolve_file(handle, &file)) return -tz_os_bad_handle();
    int64_t status = tz_os_read_into_file(&file, data, data_length);
    tz_os_release_file(handle);
    return status;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_read_into(int64_t handle, unsigned char *data, int64_t data_length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_read_into_now(handle, data, data_length);
    TZ_BLOCKING_EXIT();
    return status;
}

// E26: a descriptor of the caller's own for the file of a readable handle (>= 0), or the negated status.
// Net.send_file reads the file at offsets of its own through it (net.c), so the position of the handle stays
// where it is. The duplicate is made under the lock of the table: a close takes the handle out of the table
// under that lock before it closes the descriptor, so the descriptor that is duplicated is the handle's, and what
// another thread closes and opens afterwards does not reach the caller, who gives the duplicate back to
// tsuzuri_os_file_release.
TZ_OS_API int64_t tsuzuri_os_file_acquire(int64_t handle) {
    tz_os_files_enter();
    int descriptor = handle == TZ_OS_HANDLE_STDIN ? STDIN_FILENO : -1;
    struct tz_os_file *file = tz_os_file_of(handle);
    if (file != NULL && file->readable) descriptor = file->descriptor;
    int64_t result = -tz_os_bad_handle();
    if (descriptor >= 0) {
        int own = fcntl(descriptor, F_DUPFD_CLOEXEC, 0);
        result = own < 0 ? -tz_os_error(errno) : (int64_t)own;
    }
    pthread_mutex_unlock(&tz_os_files_lock);
    return result;
}

// Closes what tsuzuri_os_file_acquire gave; a negated status is nothing to close.
TZ_OS_API void tsuzuri_os_file_release(int64_t file) {
    if (file >= 0) close((int)file);
}

// E27: writes all bytes of a borrowed slice directly to a handle with zero allocation or copy.
static int64_t tz_os_write_slice_file(int64_t handle, const struct tz_os_file *file, const unsigned char *data, int64_t data_length) {
    if (!file->writable) return tz_os_bad_handle();
    if (data_length < 0) return tz_os_invalid_input();
    if (data_length == 0) {
        if (tz_os_is_std_handle(handle) && tz_os_std_absent(file->descriptor)) return tz_os_error(errno);
        return 0;
    }
    return tz_os_write_fd_all(file->descriptor, data, data_length, file->silent);
}

static int64_t tz_os_write_slice_now(int64_t handle, const unsigned char *data, int64_t data_length) {
    struct tz_os_file file;
    if (!tz_os_resolve_file(handle, &file)) return tz_os_bad_handle();
    int64_t status = tz_os_write_slice_file(handle, &file, data, data_length);
    tz_os_release_file(handle);
    return status;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_write_slice(int64_t handle, const unsigned char *data, int64_t data_length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_write_slice_now(handle, data, data_length);
    TZ_BLOCKING_EXIT();
    return status;
}

// Closes a file; the handle is invalid afterwards even when the system reports a failure.
// Reserved standard-stream handles cannot be closed. While a call is reading or writing the file (G79), the
// handle is taken away at once. The close of a regular file then waits for those calls (G82: the caller is inside
// TZ_BLOCKING_ENTER, so a tzroutine has let its P go) and closes the descriptor; the close of another kind of file
// succeeds without waiting, and the last of those calls closes the descriptor when it ends.
static int64_t tz_os_close_now(int64_t handle) {
    if (tz_os_is_std_handle(handle)) return tz_os_invalid_input();
    tz_os_files_enter();
    struct tz_os_file *file = tz_os_file_of(handle);
    int found = file != NULL;
    int descriptor = -1;
    if (found) {
        file->generation = 0;
        if (file->uses != 0 && file->regular) {
            // The close's own count keeps the slot taken; the table may move while the lock is not held.
            size_t slot = (size_t)((uint64_t)handle & UINT64_C(0xffffffff)) - 1;
            file->uses++;
            do {
                pthread_cond_wait(&tz_os_file_idle, &tz_os_files_lock);
                file = &tz_os_files[slot];
            } while (file->uses != 1);
            file->uses = 0;
        }
        if (file->uses == 0) {
            descriptor = file->descriptor;
            tz_os_file_vacate();
        }
    }
    pthread_mutex_unlock(&tz_os_files_lock);
    if (!found) return tz_os_bad_handle();
    if (descriptor < 0) return 0;
    int result = close(descriptor);
    int error = errno;
    // After EINTR the descriptor state is unspecified, and retrying could close another one.
    return result != 0 && error != EINTR ? tz_os_error(error) : 0;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_close(int64_t handle) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_close_now(handle);
    TZ_BLOCKING_EXIT();
    return status;
}

// Output captured from a child stays below this many bytes in all, or the child is killed.
struct tz_os_capture {
    int descriptor;
    unsigned char *data;
    size_t length;
    size_t capacity;
};

// Reads what a child's pipe has, until it would block or `allowed` more bytes are in, so a child that keeps
// its pipe full cannot make this loop (and the buffer) grow past the budget. A false result is an
// allocation failure.
static int tz_os_drain(struct tz_os_capture *capture, size_t allowed) {
    while (allowed > 0) {
        if (capture->length == capture->capacity) {
            size_t next = capture->capacity == 0 ? 4096 : capture->capacity * 2;
            if (next - capture->length > allowed) next = capture->length + allowed;
            unsigned char *larger = tz_os_grow(capture->data, capture->capacity, next);
            if (larger == NULL) return 0;
            capture->data = larger;
            capture->capacity = next;
        }
        size_t room = capture->capacity - capture->length;
        if (room > allowed) room = allowed;
        ssize_t count = read(capture->descriptor, capture->data + capture->length, room);
        if (count > 0) {
            capture->length += (size_t)count;
            allowed -= (size_t)count;
            continue;
        }
        if (count == 0) {
            close(capture->descriptor);
            capture->descriptor = -1;
            return 1;
        }
        if (errno == EINTR) continue;
        if (errno == EAGAIN || errno == EWOULDBLOCK) return 1;
        close(capture->descriptor);
        capture->descriptor = -1;
        return 1;
    }
    return 1;
}

static void tz_os_close_pipe(int pipe_ends[2]) {
    if (pipe_ends[0] >= 0) close(pipe_ends[0]);
    if (pipe_ends[1] >= 0) close(pipe_ends[1]);
}

static int tz_os_make_pipe(int pipe_ends[2]) {
    pipe_ends[0] = pipe_ends[1] = -1;
#if defined(__linux__)
    // GC98: Linux sets FD_CLOEXEC atomically so a concurrent posix_spawnp cannot inherit this pipe.
    return pipe2(pipe_ends, O_CLOEXEC) == 0;
#else
    if (pipe(pipe_ends) != 0) return 0;
    for (int index = 0; index < 2; index++) {
        if (fcntl(pipe_ends[index], F_SETFD, FD_CLOEXEC) != 0) {
            tz_os_close_pipe(pipe_ends);
            pipe_ends[0] = pipe_ends[1] = -1;
            return 0;
        }
    }
    return 1;
#endif
}

static int tz_os_spawn_stdio(posix_spawn_file_actions_t *actions, int source, int target) {
#if defined(__APPLE__)
    // Darwin's adddup2 leaves FD_CLOEXEC set when source == target (and POSIX_SPAWN_CLOEXEC_DEFAULT
    // closes every descriptor that no action marks for the child), so inherit marks it in place (G98).
    if (source == target) return posix_spawn_file_actions_addinherit_np(actions, target);
#endif
    return posix_spawn_file_actions_adddup2(actions, source, target);
}

// Runs a program without a shell: `arguments` is the NUL-terminated argument list after the program name,
// `input` goes to its standard input, which is then closed. The result is two little-endian i32 (the exit
// code, or -1 and then the signal that ended it), two little-endian u64 (the lengths of the output and the
// error stream), and the two streams.
static int64_t tz_os_spawn_now(struct tz_os_buffer *output, const unsigned char *program, int64_t program_length, const unsigned char *arguments, int64_t arguments_length, const unsigned char *input, int64_t input_length) {
    tz_os_clear(output);
    int64_t status = 0;
    char *name = tz_os_name(program, program_length, &status);
    if (name == NULL) return status;
    if (name[0] == '\0' || arguments_length < 0 || input_length < 0) {
        free(name);
        return tz_os_invalid_input();
    }
    size_t count = 0;
    for (int64_t index = 0; index < arguments_length; index++) {
        if (arguments[index] == 0) count++;
    }
    char *copy = malloc((size_t)arguments_length + 1);
    char **argv = calloc(count + 2, sizeof(char *));
    if (copy == NULL || argv == NULL) {
        free(copy);
        free(argv);
        free(name);
        return tz_os_status(TZ_OS_OTHER, ENOMEM);
    }
    if (arguments_length > 0) memcpy(copy, arguments, (size_t)arguments_length);
    copy[arguments_length] = '\0';
    argv[0] = name;
    size_t start = 0, position = 1;
    for (int64_t index = 0; index < arguments_length; index++) {
        if (arguments[index] == 0) {
            argv[position++] = copy + start;
            start = (size_t)index + 1;
        }
    }
    int standard_input[2] = {-1, -1}, standard_output[2] = {-1, -1}, standard_error[2] = {-1, -1};
    posix_spawn_file_actions_t actions;
    pid_t child = 0;
    int error = 0;
    int pipes_ready = tz_os_make_pipe(standard_input);
    pipes_ready = pipes_ready && tz_os_make_pipe(standard_output);
    pipes_ready = pipes_ready && tz_os_make_pipe(standard_error);
    if (!pipes_ready) {
        error = errno;
        tz_os_close_pipe(standard_input);
        tz_os_close_pipe(standard_output);
        tz_os_close_pipe(standard_error);
        free(copy);
        free(argv);
        free(name);
        return tz_os_error(error);
    }
    error = posix_spawn_file_actions_init(&actions);
    if (error == 0) {
#if defined(__APPLE__)
        // macOS lacks pipe2, SOCK_CLOEXEC, accept4, and kqueue1, so POSIX_SPAWN_CLOEXEC_DEFAULT closes every
        // parent descriptor except 0, 1, and 2 set up in `actions`, including any descriptor between creation
        // and fcntl(FD_CLOEXEC) on another thread (G98).
        posix_spawnattr_t attributes;
        error = posix_spawnattr_init(&attributes);
        if (error == 0) {
            error = posix_spawnattr_setflags(&attributes, POSIX_SPAWN_CLOEXEC_DEFAULT);
            if (error == 0) error = tz_os_spawn_stdio(&actions, standard_input[0], 0);
            if (error == 0) error = tz_os_spawn_stdio(&actions, standard_output[1], 1);
            if (error == 0) error = tz_os_spawn_stdio(&actions, standard_error[1], 2);
            if (error == 0) error = posix_spawnp(&child, name, &actions, &attributes, argv, TZ_OS_ENVIRON);
            posix_spawnattr_destroy(&attributes);
        }
#else
        error = tz_os_spawn_stdio(&actions, standard_input[0], 0);
        if (error == 0) error = tz_os_spawn_stdio(&actions, standard_output[1], 1);
        if (error == 0) error = tz_os_spawn_stdio(&actions, standard_error[1], 2);
        if (error == 0) error = posix_spawnp(&child, name, &actions, NULL, argv, TZ_OS_ENVIRON);
#endif
        posix_spawn_file_actions_destroy(&actions);
    }
    close(standard_input[0]);
    close(standard_output[1]);
    close(standard_error[1]);
    free(copy);
    free(argv);
    free(name);
    if (error != 0) {
        close(standard_input[1]);
        close(standard_output[0]);
        close(standard_error[0]);
        return tz_os_error(error);
    }
    // GC98: only writes to this pipe suppress SIGPIPE; the process-wide disposition is never changed.
    int writing = standard_input[1];
    size_t written = 0;
    struct tz_os_capture streams[2] = {{standard_output[0], NULL, 0, 0}, {standard_error[0], NULL, 0, 0}};
    fcntl(writing, F_SETFL, fcntl(writing, F_GETFL) | O_NONBLOCK);
    for (int index = 0; index < 2; index++) fcntl(streams[index].descriptor, F_SETFL, fcntl(streams[index].descriptor, F_GETFL) | O_NONBLOCK);
    if (input_length == 0) {
        close(writing);
        writing = -1;
    } else {
#if defined(__APPLE__)
        fcntl(writing, F_SETNOSIGPIPE, 1);
#endif
    }
    int failed = 0, too_much = 0;
    while (writing >= 0 || streams[0].descriptor >= 0 || streams[1].descriptor >= 0) {
        struct pollfd waiting[3];
        int kinds[3], total = 0;
        if (writing >= 0) {
            waiting[total].fd = writing;
            waiting[total].events = POLLOUT;
            kinds[total++] = 2;
        }
        for (int index = 0; index < 2; index++) {
            if (streams[index].descriptor < 0) continue;
            waiting[total].fd = streams[index].descriptor;
            waiting[total].events = POLLIN;
            kinds[total++] = index;
        }
        if (poll(waiting, (nfds_t)total, -1) < 0) {
            if (errno == EINTR) continue;
            failed = errno;
            break;
        }
        for (int index = 0; index < total; index++) {
            if (waiting[index].revents == 0) continue;
            if (kinds[index] == 2) {
                size_t chunk = (size_t)input_length - written;
                if (chunk > 65536) chunk = 65536;
#if defined(__APPLE__)
                ssize_t count_written = write(writing, input + written, chunk);
                int write_errno = count_written < 0 ? errno : 0;
#else
                struct tz_os_sigpipe_guard sigpipe_guard;
                tz_os_sigpipe_enter(&sigpipe_guard);
                ssize_t count_written = write(writing, input + written, chunk);
                int write_errno = count_written < 0 ? errno : 0;
                tz_os_sigpipe_leave(&sigpipe_guard, write_errno);
#endif
                if (count_written > 0) written += (size_t)count_written;
                // The child closing its input ends the writing; nothing is lost that it would have read.
                if ((count_written < 0 && write_errno != EINTR && write_errno != EAGAIN && write_errno != EWOULDBLOCK) || written == (size_t)input_length) {
                    close(writing);
                    writing = -1;
                }
            } else {
                // A read stops one byte past the limit, which the check after this loop treats as too much.
                size_t allowed = (size_t)TZ_OS_MAX_CAPTURE + 1 - streams[0].length - streams[1].length;
                if (!tz_os_drain(&streams[kinds[index]], allowed)) failed = ENOMEM;
            }
        }
        if (failed) break;
        if ((int64_t)(streams[0].length + streams[1].length) > TZ_OS_MAX_CAPTURE) {
            too_much = 1;
            break;
        }
    }
    if (failed || too_much) kill(child, SIGKILL);
    if (writing >= 0) close(writing);
    for (int index = 0; index < 2; index++) {
        if (streams[index].descriptor >= 0) close(streams[index].descriptor);
    }
    int wait_status = 0;
    while (waitpid(child, &wait_status, 0) < 0) {
        if (errno != EINTR) {
            wait_status = 0;
            if (!failed) failed = errno;
            break;
        }
    }
    int64_t result = 0;
    if (failed || too_much) {
        result = tz_os_status(TZ_OS_OTHER, too_much ? EFBIG : failed);
    } else {
        int code = WIFEXITED(wait_status) ? WEXITSTATUS(wait_status) : -1;
        int signal_number = WIFSIGNALED(wait_status) ? WTERMSIG(wait_status) : 0;
        size_t total = 24 + streams[0].length + streams[1].length;
        unsigned char *bytes = tsuzuri_alloc((int64_t)total);
        for (int index = 0; index < 4; index++) {
            bytes[index] = (unsigned char)((uint32_t)code >> (8 * index));
            bytes[4 + index] = (unsigned char)((uint32_t)signal_number >> (8 * index));
        }
        tz_os_put_i64(bytes + 8, (int64_t)streams[0].length);
        tz_os_put_i64(bytes + 16, (int64_t)streams[1].length);
        if (streams[0].length > 0) memcpy(bytes + 24, streams[0].data, streams[0].length);
        if (streams[1].length > 0) memcpy(bytes + 24 + streams[0].length, streams[1].data, streams[1].length);
        output->data = bytes;
        output->length = (int64_t)total;
    }
    free(streams[0].data);
    free(streams[1].data);
    return result;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_spawn(struct tz_os_buffer *output, const unsigned char *program, int64_t program_length, const unsigned char *arguments, int64_t arguments_length, const unsigned char *input, int64_t input_length) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_spawn_now(output, program, program_length, arguments, arguments_length, input, input_length);
    TZ_BLOCKING_EXIT();
    return status;
}

static int64_t tz_os_random_now(struct tz_os_buffer *output, int64_t count) {
    tz_os_clear(output);
    if (count < 0 || count > TZ_OS_MAX_RANDOM) return tz_os_invalid_input();
    if (count == 0) return 0;
    unsigned char *bytes = tsuzuri_alloc(count);
    for (int64_t offset = 0; offset < count;) {
        size_t chunk = (size_t)(count - offset < 256 ? count - offset : 256);
        if (getentropy(bytes + offset, chunk) != 0) {
            int error = errno;
            tsuzuri_free(bytes);
            return tz_os_error(error);
        }
        offset += (int64_t)chunk;
    }
    output->data = bytes;
    output->length = count;
    return 0;
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_random(struct tz_os_buffer *output, int64_t count) {
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_random_now(output, count);
    TZ_BLOCKING_EXIT();
    return status;
}

// op 0 is the monotonic clock and 1 the Unix clock, both in nanoseconds; INT64_MIN reports failure.
TZ_OS_API int64_t tsuzuri_os_clock(int32_t operation) {
    struct timespec now;
    if (clock_gettime(operation == 0 ? CLOCK_MONOTONIC : CLOCK_REALTIME, &now) != 0) return INT64_MIN;
    if (now.tv_sec < 0 || now.tv_sec > (INT64_MAX - now.tv_nsec) / INT64_C(1000000000)) return INT64_MIN;
    return (int64_t)now.tv_sec * INT64_C(1000000000) + (int64_t)now.tv_nsec;
}

TZ_OS_API int64_t tsuzuri_os_sleep(int64_t milliseconds) {
    if (milliseconds < 0) return tz_os_invalid_input();
    if (milliseconds == 0) return 0;
    int32_t (*hook)(int64_t) = atomic_load_explicit(&tsuzuri_os_sleep_hook, memory_order_acquire);
    if (hook != NULL && hook(milliseconds > INT64_MAX / 1000000 ? INT64_MAX : milliseconds * 1000000)) return 0;
    struct timespec remaining;
    remaining.tv_sec = (time_t)(milliseconds / 1000);
    remaining.tv_nsec = (long)(milliseconds % 1000) * 1000000L;
    while (nanosleep(&remaining, &remaining) != 0) {
        if (errno != EINTR) return tz_os_error(errno);
    }
    return 0;
}

#if defined(TZ_OS_VERSION)
#if defined(__APPLE__)
#include <sys/sysctl.h>
TZ_OS_API int64_t tsuzuri_os_version(struct tz_os_buffer *output) {
    tz_os_clear(output);
    char buf[128];
    size_t len = sizeof buf;
    if (sysctlbyname("kern.osproductversion", buf, &len, NULL, 0) != 0) {
        return tz_os_error(errno);
    }
    buf[sizeof buf - 1] = '\0';
    size_t n = strlen(buf);
    return tz_os_deliver(output, (const unsigned char *)buf, n);
}
#else
#include <sys/utsname.h>
TZ_OS_API int64_t tsuzuri_os_version(struct tz_os_buffer *output) {
    tz_os_clear(output);
    struct utsname info;
    if (uname(&info) != 0) return tz_os_error(errno);
    size_t n = strlen(info.release);
    return tz_os_deliver(output, (const unsigned char *)info.release, n);
}
#endif
#endif

// TensorIO (NC11): a read-only mapping of a whole regular file. The driver defines the macro only for a
// program that reaches the functions, so the object of every other program stays as it was. The record is
// the address and the length as little-endian 64-bit integers; an empty file has no mapping (0 and 0).
// The descriptor is closed at once: the mapping keeps the file. `MAP_PRIVATE` without `PROT_WRITE` never
// writes the file, and nothing in the process can write the pages.
#if defined(TZ_OS_MAP)
#include <sys/mman.h>
static int64_t tz_os_map_now(struct tz_os_buffer *output, const unsigned char *path, int64_t length) {
    int64_t status = 0;
    char *name = tz_os_name(path, length, &status);
    if (name == NULL) return status;
    // `O_NONBLOCK` changes nothing for a regular file, and it keeps the open of a FIFO without a writer from
    // waiting: the check below refuses the FIFO at once.
    int descriptor = tz_os_open(name, O_RDONLY | O_NONBLOCK);
    int error = errno;
    free(name);
    if (descriptor < 0) return tz_os_error(error);
    struct stat information;
    if (fstat(descriptor, &information) != 0) {
        error = errno;
        close(descriptor);
        return tz_os_error(error);
    }
    if (!S_ISREG(information.st_mode)) {
        close(descriptor);
        return S_ISDIR(information.st_mode) ? tz_os_error(EISDIR) : tz_os_invalid_input();
    }
    if (information.st_size < 0 || (uint64_t)information.st_size > (uint64_t)SIZE_MAX / 2) {
        close(descriptor);
        return tz_os_status(TZ_OS_OTHER, EFBIG);
    }
    void *address = NULL;
    if (information.st_size > 0) {
        address = mmap(NULL, (size_t)information.st_size, PROT_READ, MAP_PRIVATE, descriptor, 0);
        if (address == MAP_FAILED) {
            error = errno;
            close(descriptor);
            return tz_os_error(error);
        }
    }
    close(descriptor);
    unsigned char record[16];
    tz_os_put_i64(record, (int64_t)(intptr_t)address);
    tz_os_put_i64(record + 8, (int64_t)information.st_size);
    return tz_os_deliver(output, record, sizeof record);
}

// TZ08: a tzroutine in this call lets its P go.
TZ_OS_API int64_t tsuzuri_os_map(struct tz_os_buffer *output, const unsigned char *path, int64_t length) {
    tz_os_clear(output);
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_map_now(output, path, length);
    TZ_BLOCKING_EXIT();
    return status;
}

// Releases what `tsuzuri_os_map` returned; the record of an empty file has nothing to release.
TZ_OS_API int64_t tsuzuri_os_unmap(int64_t address, int64_t length) {
    if (address == 0 || length <= 0) return 0;
    return munmap((void *)(intptr_t)address, (size_t)length) == 0 ? 0 : tz_os_error(errno);
}
#endif

// Env.exe (M15): the absolute path of the running executable. The driver defines the macro
// only for a program that reaches the function, so the object of every other program stays as it was.
#if defined(TZ_OS_EXECUTABLE_PATH)
#if defined(__APPLE__)
#include <mach-o/dyld.h>
// `_NSGetExecutablePath` gives the path that the process was started with, which may hold `..` and
// symbolic links; `realpath` makes it the canonical one.
static int64_t tz_os_executable_path_now(struct tz_os_buffer *output) {
    uint32_t capacity = 1024;
    char *raw;
    for (;;) {
        raw = malloc(capacity);
        if (raw == NULL) return tz_os_status(TZ_OS_OTHER, ENOMEM);
        uint32_t needed = capacity;
        if (_NSGetExecutablePath(raw, &needed) == 0) break;
        free(raw);
        // The buffer was too small, and `needed` is the size that the path takes.
        if (needed <= capacity || needed > TZ_OS_MAX_CURRENT_DIR) return tz_os_status(TZ_OS_OTHER, ERANGE);
        capacity = needed;
    }
    char *real = realpath(raw, NULL);
    int error = errno;
    free(raw);
    if (real == NULL) return tz_os_error(error);
    int64_t status = tz_os_deliver(output, (const unsigned char *)real, strlen(real));
    free(real);
    return status;
}
#else
// Linux: the link `/proc/self/exe` holds the canonical path (with ` (deleted)` after the file is removed).
static int64_t tz_os_executable_path_now(struct tz_os_buffer *output) {
    size_t capacity = 4096;
    for (;;) {
        char *buffer = malloc(capacity);
        if (buffer == NULL) return tz_os_status(TZ_OS_OTHER, ENOMEM);
        ssize_t length = readlink("/proc/self/exe", buffer, capacity);
        if (length < 0) {
            int error = errno;
            free(buffer);
            return tz_os_error(error);
        }
        // A result that fills the buffer may have been cut.
        if ((size_t)length < capacity) {
            int64_t status = tz_os_deliver(output, (const unsigned char *)buffer, (size_t)length);
            free(buffer);
            return status;
        }
        free(buffer);
        if (capacity >= TZ_OS_MAX_CURRENT_DIR) return tz_os_status(TZ_OS_OTHER, ERANGE);
        capacity *= 2;
    }
}
#endif

TZ_OS_API int64_t tsuzuri_os_executable_path(struct tz_os_buffer *output) {
    tz_os_clear(output);
    TZ_BLOCKING_ENTER();
    int64_t status = tz_os_executable_path_now(output);
    TZ_BLOCKING_EXIT();
    return status;
}
#endif
#endif
