// Sockets of the standard Net module (E09): TCP streams and listeners, UDP sockets, and name resolution. macOS
// and Linux use POSIX sockets and Windows uses Winsock (the driver links ws2_32). The driver links this file when
// the program reaches Net.__*.
//
// A socket is a handle, (generation << 32) | (slot + 1), into a table of open sockets. Every open gets the
// next generation, which wraps only after 2^31 opens, so a closed or stale handle is rejected (InvalidInput,
// EBADF) instead of reaching whichever socket now has the descriptor number. Inside, every socket is
// non-blocking: a call that may wait tries the system call, waits for readiness until the deadline of the
// whole call, and tries again.
//
// Every function that returns bytes writes its descriptor first and on every path (NULL and 0 on failure), and
// returns a status: 0 on success or (kind << 32) | (code & 0xffffffff) with the kinds of os.c (1 NotFound,
// 2 PermissionDenied, 3 AlreadyExists, 4 InvalidInput, 5 InvalidEncoding, 6 Interrupted, 7 Other).
// tsuzuri_net_open and tsuzuri_net_accept return a handle (positive) or the negated status instead.
// An address crosses as a 20-byte record: family 4 or 6, 0, the port (big endian), and 16 address bytes (an
// IPv4 address is the last 4). The feature macros must come before the first include.
//
// A timeout of 0 means "try once": a call that would have to wait returns TZ_NET_PENDING (kind Other, code 0),
// which no system failure has. A wait on a tzroutine waits in the scheduler's netpoller (TZ08), and any other
// wait in poll.
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#if defined(_WIN32)
// Another part of the same translation unit may define this macro too, to the same value.
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
// The request that turns off the WSAECONNRESET of a UDP socket (mstcpip.h of one SDK, nowhere in another).
#ifndef SIO_UDP_CONNRESET
#define SIO_UDP_CONNRESET _WSAIOW(IOC_VENDOR, 12)
#endif
#ifndef SIO_KEEPALIVE_VALS
#define SIO_KEEPALIVE_VALS _WSAIOW(IOC_VENDOR, 4)
#endif
#ifndef SOMAXCONN_HINT
#define SOMAXCONN_HINT(b) (-(int)(b))
#endif
struct tz_net_tcp_keepalive {
    u_long onoff;
    u_long keepalivetime;
    u_long keepaliveinterval;
};
struct tz_net_sockaddr_un {
    ADDRESS_FAMILY sun_family;
    char sun_path[108];
};
// The MSVC target reads this request for the import library; a MinGW target takes it from the link line (-lws2_32).
#if defined(_MSC_VER)
#pragma comment(lib, "ws2_32.lib")
#endif
// The scheduler's netpoller (src/runtime/tzroutine.c, TZ08) polls sockets when this file is in the unit.
#define TZ_NET_WINSOCK 1
#else
#include <arpa/inet.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <pthread.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#if defined(__linux__)
#include <signal.h>
#include <sys/sendfile.h>
#endif
#endif
#include <errno.h>
#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// The platform layer. The system's error numbers get names of their own, so that this file never redefines the
// errno names that the rest of the runtime reads.
#if defined(_WIN32)
#define TZ_NET_API
typedef SOCKET tz_net_fd;
typedef WSAPOLLFD tz_net_pollfd;
#define TZ_NET_NO_FD INVALID_SOCKET
#define TZ_NET_POLL_READ POLLRDNORM
#define TZ_NET_POLL_WRITE POLLWRNORM
#define TZ_NET_SEND_FLAGS 0
#define TZ_NET_SHUTDOWN_READ SD_RECEIVE
#define TZ_NET_SHUTDOWN_WRITE SD_SEND
#define TZ_NET_SHUTDOWN_BOTH SD_BOTH
#define TZ_NET_E_INTR WSAEINTR
#define TZ_NET_E_WOULDBLOCK WSAEWOULDBLOCK
#define TZ_NET_E_INPROGRESS WSAEINPROGRESS
#define TZ_NET_E_ACCES WSAEACCES
#define TZ_NET_E_ADDRINUSE WSAEADDRINUSE
#define TZ_NET_E_ADDRNOTAVAIL WSAEADDRNOTAVAIL
#define TZ_NET_E_AFNOSUPPORT WSAEAFNOSUPPORT
#define TZ_NET_E_INVAL WSAEINVAL
#define TZ_NET_E_MSGSIZE WSAEMSGSIZE
#define TZ_NET_E_TIMEDOUT WSAETIMEDOUT
#define TZ_NET_E_CONNABORTED WSAECONNABORTED
#define TZ_NET_E_CONNREFUSED WSAECONNREFUSED
#define TZ_NET_E_CONNRESET WSAECONNRESET
#define TZ_NET_E_PIPE WSAESHUTDOWN
#define TZ_NET_E_NOTCONN WSAENOTCONN
#define TZ_NET_E_NETUNREACH WSAENETUNREACH
#define TZ_NET_E_HOSTUNREACH WSAEHOSTUNREACH
#define TZ_NET_E_NETDOWN WSAENETDOWN
#define TZ_NET_E_HOSTDOWN WSAEHOSTDOWN
#define TZ_NET_E_BADF WSAEBADF
#define TZ_NET_E_MFILE WSAEMFILE
#define TZ_NET_E_NOMEM WSA_NOT_ENOUGH_MEMORY
#else
#define TZ_NET_API __attribute__((weak, visibility("hidden")))
typedef int tz_net_fd;
typedef struct pollfd tz_net_pollfd;
#define TZ_NET_NO_FD (-1)
#define TZ_NET_POLL_READ POLLIN
#define TZ_NET_POLL_WRITE POLLOUT
#define TZ_NET_SHUTDOWN_READ SHUT_RD
#define TZ_NET_SHUTDOWN_WRITE SHUT_WR
#define TZ_NET_SHUTDOWN_BOTH SHUT_RDWR
#define TZ_NET_E_INTR EINTR
#define TZ_NET_E_INPROGRESS EINPROGRESS
#define TZ_NET_E_ACCES EACCES
#define TZ_NET_E_ADDRINUSE EADDRINUSE
#define TZ_NET_E_ADDRNOTAVAIL EADDRNOTAVAIL
#define TZ_NET_E_AFNOSUPPORT EAFNOSUPPORT
#define TZ_NET_E_INVAL EINVAL
#define TZ_NET_E_MSGSIZE EMSGSIZE
#define TZ_NET_E_TIMEDOUT ETIMEDOUT
#define TZ_NET_E_CONNABORTED ECONNABORTED
#define TZ_NET_E_CONNREFUSED ECONNREFUSED
#define TZ_NET_E_CONNRESET ECONNRESET
#define TZ_NET_E_PIPE EPIPE
#define TZ_NET_E_NOTCONN ENOTCONN
#define TZ_NET_E_NETUNREACH ENETUNREACH
#define TZ_NET_E_HOSTUNREACH EHOSTUNREACH
#define TZ_NET_E_NETDOWN ENETDOWN
#define TZ_NET_E_HOSTDOWN EHOSTDOWN
#define TZ_NET_E_BADF EBADF
#define TZ_NET_E_MFILE EMFILE
#define TZ_NET_E_NOMEM ENOMEM
#if EAGAIN == EWOULDBLOCK
#define TZ_NET_E_WOULDBLOCK EAGAIN
#else
#define TZ_NET_E_WOULDBLOCK EAGAIN
#define TZ_NET_E_WOULDBLOCK_ALSO EWOULDBLOCK
#endif
#endif

/* The blocking-call hooks (TZ08): os.c, io.c, net.c and gpu.c call them around a call that may wait
 * for the OS, and the scheduler sets them when it starts (tzr_init), so that a tzroutine in such a
 * call lets sysmon give its P away. The parts of the runtime are one translation unit, so the first
 * part that has this block defines them; a program without tzroutines leaves them null. */
#ifndef TSUZURI_BLOCKING_HOOKS_DEFINED
#define TSUZURI_BLOCKING_HOOKS_DEFINED
#include <stdatomic.h>
#if defined(TZ_NO_BLOCKING_HOOKS)
#define TZ_BLOCKING_ENTER() ((void)0)
#define TZ_BLOCKING_EXIT() ((void)0)
#else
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

// Writing to a socket whose peer is gone must be an error, not SIGPIPE: MSG_NOSIGNAL where it exists, and
// SO_NOSIGPIPE on every socket where that is the way (macOS). Windows has no such signal.
#if !defined(_WIN32)
#if defined(MSG_NOSIGNAL)
#define TZ_NET_SEND_FLAGS MSG_NOSIGNAL
#elif defined(SO_NOSIGPIPE)
#define TZ_NET_SEND_FLAGS 0
#else
#error "Net needs MSG_NOSIGNAL or SO_NOSIGPIPE so that a closed peer does not end the process with SIGPIPE"
#endif
#endif

// Linux creates and accepts a socket that is already non-blocking and closed on exec, with no window in
// which a program started by another thread could inherit it.
#if defined(__linux__) && defined(SOCK_CLOEXEC) && defined(SOCK_NONBLOCK)
#define TZ_NET_ATOMIC_FLAGS 1
#endif

extern void *tsuzuri_alloc(int64_t size);
extern void tsuzuri_free(void *pointer);

struct tz_net_buffer {
    unsigned char *data;
    int64_t length;
};

enum {
    TZ_NET_NOT_FOUND = 1,
    TZ_NET_PERMISSION_DENIED = 2,
    TZ_NET_ALREADY_EXISTS = 3,
    TZ_NET_INVALID_INPUT = 4,
    TZ_NET_INTERRUPTED = 6,
    TZ_NET_OTHER = 7,
};

enum {
    TZ_NET_STREAM = 1,
    TZ_NET_LISTENER = 2,
    TZ_NET_DATAGRAM = 3,
    TZ_NET_UNIX_STREAM = 4,
    TZ_NET_UNIX_LISTENER = 5,
};

#define TZ_NET_RECORD 20
#define TZ_NET_MAX_READ (INT64_C(1) << 24)
#define TZ_NET_STACK_READ 65536
#define TZ_NET_MAX_DATAGRAM 65536
#define TZ_NET_MAX_RESOLVED 64
#define TZ_NET_MAX_SEND (INT64_C(1) << 30)
#define TZ_NET_MAX_RECV (INT64_C(1) << 30)
#define TZ_NET_STACK_IOV 16
// What the fallback of tsuzuri_net_send_file reads of the file at once, on the stack (E26).
#define TZ_NET_SEND_FILE_BUFFER 16384
#if !defined(_WIN32) && defined(IOV_MAX) && IOV_MAX > 0 && IOV_MAX < 1024
#define TZ_NET_MAX_IOV IOV_MAX
#else
#define TZ_NET_MAX_IOV 1024
#endif

// An error number that no system reports: a call that was told not to wait would have had to.
#define TZ_NET_E_PENDING (-1)
// What tz_net_wait returns when the handle that it waited for was closed meanwhile (TZ08): the call
// reports the closed handle, as the next call on it would.
#define TZ_NET_E_CLOSED (-3)
// What tz_net_wait returns when a Context was explicitly cancelled with Context.cancel (E25).
#define TZ_NET_E_CANCELED (-4)

#if defined(TZ_NET_E_WOULDBLOCK_ALSO)
#define TZ_NET_WOULD_BLOCK(error) ((error) == TZ_NET_E_WOULDBLOCK || (error) == TZ_NET_E_WOULDBLOCK_ALSO)
#else
#define TZ_NET_WOULD_BLOCK(error) ((error) == TZ_NET_E_WOULDBLOCK)
#endif

// A connect that goes on by itself: interrupted or slow, and on Windows the way every non-blocking connect starts.
#if defined(_WIN32)
#define TZ_NET_CONNECT_PENDING(error) ((error) == TZ_NET_E_INTR || (error) == TZ_NET_E_INPROGRESS || (error) == TZ_NET_E_WOULDBLOCK)
#else
#define TZ_NET_CONNECT_PENDING(error) ((error) == TZ_NET_E_INTR || (error) == TZ_NET_E_INPROGRESS)
#endif

// ---- Locks, the clock, and the error number of the last socket call ----

#if defined(_WIN32)
typedef SRWLOCK tz_net_mutex;
#define TZ_NET_MUTEX_INIT SRWLOCK_INIT
static void tz_net_mutex_lock(tz_net_mutex *mutex) { AcquireSRWLockExclusive(mutex); }
static void tz_net_mutex_unlock(tz_net_mutex *mutex) { ReleaseSRWLockExclusive(mutex); }
typedef CONDITION_VARIABLE tz_net_cond;
#define TZ_NET_COND_INIT CONDITION_VARIABLE_INIT
static void tz_net_cond_wait(tz_net_cond *cond, tz_net_mutex *mutex) {
    if (!SleepConditionVariableSRW(cond, mutex, INFINITE, 0)) abort();
}
static void tz_net_cond_wake(tz_net_cond *cond) { WakeAllConditionVariable(cond); }

static int tz_net_errno(void) { return WSAGetLastError(); }
static void tz_net_set_errno(int error) { WSASetLastError(error); }

// The monotonic clock in nanoseconds. Whole seconds and the rest are scaled apart, so that nothing overflows.
static int64_t tz_net_now(void) {
    LARGE_INTEGER frequency, counter;
    if (!QueryPerformanceFrequency(&frequency) || !QueryPerformanceCounter(&counter) || frequency.QuadPart <= 0) abort();
    int64_t seconds = counter.QuadPart / frequency.QuadPart;
    int64_t rest = counter.QuadPart % frequency.QuadPart;
    return seconds * INT64_C(1000000000) + rest * INT64_C(1000000000) / frequency.QuadPart;
}

static INIT_ONCE tz_net_start_once = INIT_ONCE_STATIC_INIT;
static int tz_net_start_error;

static BOOL CALLBACK tz_net_start_winsock(PINIT_ONCE once, PVOID parameter, PVOID *context) {
    (void)once;
    (void)parameter;
    (void)context;
    WSADATA data;
    tz_net_start_error = WSAStartup(MAKEWORD(2, 2), &data);
    return TRUE;
}

// Winsock starts once, with the first call that needs it: 0 or the error number of WSAStartup.
static int tz_net_start(void) {
    if (!InitOnceExecuteOnce(&tz_net_start_once, tz_net_start_winsock, NULL, NULL)) return (int)GetLastError();
    return tz_net_start_error;
}

static int tz_net_close_fd(tz_net_fd descriptor) { return closesocket(descriptor); }

static int tz_net_poll(tz_net_pollfd *entries, size_t count, int timeout) { return WSAPoll(entries, (ULONG)count, timeout); }
#else
typedef pthread_mutex_t tz_net_mutex;
#define TZ_NET_MUTEX_INIT PTHREAD_MUTEX_INITIALIZER
static void tz_net_mutex_lock(tz_net_mutex *mutex) {
    if (pthread_mutex_lock(mutex) != 0) abort();
}
static void tz_net_mutex_unlock(tz_net_mutex *mutex) {
    if (pthread_mutex_unlock(mutex) != 0) abort();
}
typedef pthread_cond_t tz_net_cond;
#define TZ_NET_COND_INIT PTHREAD_COND_INITIALIZER
static void tz_net_cond_wait(tz_net_cond *cond, tz_net_mutex *mutex) {
    if (pthread_cond_wait(cond, mutex) != 0) abort();
}
static void tz_net_cond_wake(tz_net_cond *cond) {
    if (pthread_cond_broadcast(cond) != 0) abort();
}

// Not inlined: on a tzroutine a wait in the netpoller may go on on another thread (TZ08), and an inlined
// read could keep the address of the first thread's errno across it.
__attribute__((noinline)) static int tz_net_errno(void) { return errno; }
__attribute__((noinline)) static void tz_net_set_errno(int error) { errno = error; }

static int64_t tz_net_now(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) abort();
    return (int64_t)now.tv_sec * INT64_C(1000000000) + (int64_t)now.tv_nsec;
}

static int tz_net_start(void) { return 0; }

static int tz_net_close_fd(tz_net_fd descriptor) { return close(descriptor); }

static int tz_net_poll(tz_net_pollfd *entries, size_t count, int timeout) { return poll(entries, (nfds_t)count, timeout); }
#endif

// ---- Statuses ----

static int64_t tz_net_status(int kind, int code) {
    return ((int64_t)kind << 32) | (int64_t)(uint32_t)code;
}

static int64_t tz_net_error(int error) {
    int kind;
    if (error == TZ_NET_E_PENDING) return tz_net_status(TZ_NET_OTHER, 0);
    if (error == TZ_NET_E_CLOSED) return tz_net_status(TZ_NET_INVALID_INPUT, TZ_NET_E_BADF);
    if (error == TZ_NET_E_CANCELED) return tz_net_status(TZ_NET_INTERRUPTED, 0);
    switch (error) {
#if defined(_WIN32)
    case ERROR_FILE_NOT_FOUND:
    case ERROR_PATH_NOT_FOUND:
        kind = TZ_NET_NOT_FOUND;
        break;
    case ERROR_FILE_EXISTS:
    case ERROR_ALREADY_EXISTS:
        kind = TZ_NET_ALREADY_EXISTS;
        break;
#else
    case ENOENT:
    case ENOTDIR:
        kind = TZ_NET_NOT_FOUND;
        break;
    case EEXIST:
        kind = TZ_NET_ALREADY_EXISTS;
        break;
    case ENAMETOOLONG:
        kind = TZ_NET_INVALID_INPUT;
        break;
#endif
    case TZ_NET_E_ACCES:
#if !defined(_WIN32)
    case EPERM:
    case EROFS:
#endif
        kind = TZ_NET_PERMISSION_DENIED;
        break;
    case TZ_NET_E_ADDRINUSE:
        kind = TZ_NET_ALREADY_EXISTS;
        break;
    case TZ_NET_E_INVAL:
    case TZ_NET_E_AFNOSUPPORT:
    case TZ_NET_E_ADDRNOTAVAIL:
    case TZ_NET_E_MSGSIZE:
        kind = TZ_NET_INVALID_INPUT;
        break;
    case TZ_NET_E_INTR:
        kind = TZ_NET_INTERRUPTED;
        break;
    default:
        kind = TZ_NET_OTHER;
        break;
    }
    return tz_net_status(kind, error);
}

static int64_t tz_net_invalid_input(void) {
    return tz_net_status(TZ_NET_INVALID_INPUT, 0);
}

// A handle that is closed, stale, or of another kind of socket.
static int64_t tz_net_bad_handle(void) {
    return tz_net_status(TZ_NET_INVALID_INPUT, TZ_NET_E_BADF);
}

static void tz_net_clear(struct tz_net_buffer *output) {
    output->data = NULL;
    output->length = 0;
}

// Copies `length` bytes into a buffer the caller of the descriptor owns.
static int64_t tz_net_deliver(struct tz_net_buffer *output, const unsigned char *bytes, size_t length) {
    tz_net_clear(output);
    if (length == 0) return 0;
    if (length > (size_t)INT64_MAX) return tz_net_status(TZ_NET_OTHER, TZ_NET_E_NOMEM);
    unsigned char *copy = tsuzuri_alloc((int64_t)length);
    memcpy(copy, bytes, length);
    output->data = copy;
    output->length = (int64_t)length;
    return 0;
}

// ---- The segmented table of open sockets (PR11) ----
//
// Slots live in non-moving fixed-size chunks so lock-free readers (`tz_net_find` and `tz_net_still_open`)
// never race with `realloc`. Chunk 0 is static BSS (zero heap allocations up to 256 concurrent sockets);
// higher chunks are allocated under `tz_net_table_lock` and published with release semantics. Each slot
// packs `(generation << 32) | (family << 8) | kind` in `state` (`kind == 0` when closed) and pairs an
// acquire-read of `state`, an acquire-read of `descriptor`, and a second acquire-read of `state` with
// release-stores in `tz_net_register` and `tz_net_forget`.
//
// A call makes every system call on the descriptor of a handle between `tz_net_pin` and `tz_net_unpin` (G80), which
// count it in `pins` of the slot without a lock. A close makes the handle dead at once (`state` 0) and wakes the
// waits, but it closes the descriptor, and frees the slot for another socket, only when no call is counted: until
// then the system cannot give the descriptor's number to another socket, so a call never sends to, or receives
// from, a socket that was opened after its handle was closed. The close waits for that (G82), so the descriptor is
// closed when it returns. A pin is around one system call that does not wait, so the close waits for a moment; a
// call does not wait with a pin: it waits as before, pins again, and finds the handle closed then. A wait that
// polls is in `waiters` of the slot meanwhile, where the close finds it (G83, "The waits that poll" below): the
// close wakes it and counts it in `pins` until it has left its poll, which holds the socket open in the system as a
// call does (Linux keeps a socket that is polled alive, and bound to its address, after the close of its descriptor).

#define TZ_NET_CHUNK_BITS 8u
#define TZ_NET_CHUNK_SIZE (1u << TZ_NET_CHUNK_BITS)
#define TZ_NET_CHUNK_MASK (TZ_NET_CHUNK_SIZE - 1u)
#define TZ_NET_MAX_CHUNKS 16384u
#define TZ_NET_MAX_SLOTS (TZ_NET_MAX_CHUNKS * TZ_NET_CHUNK_SIZE)

struct tz_net_waiter;

struct tz_net_slot {
    _Atomic uintptr_t descriptor;
    _Atomic uint64_t state;
    // The calls that are inside a system call on the descriptor, the waits that the close of the handle has woken
    // and that have not left their poll of it, and TZ_NET_PIN_CLOSING from the close of the handle until the close
    // takes the value from exactly TZ_NET_PIN_CLOSING to 0, which is when it closes the descriptor.
    _Atomic uint32_t pins;
    uint32_t next_free; // guarded by tz_net_table_lock: the next free 1-based slot, or 0
    // The waits that poll the descriptor (G83). Written under tz_net_wait_lock; a close reads it without the lock.
    _Atomic(struct tz_net_waiter *) waiters;
};

#define TZ_NET_PIN_CLOSING UINT32_C(0x80000000)

struct tz_net_socket {
    tz_net_fd descriptor;
    int kind;
    int family;
    int64_t generation;
    struct tz_net_slot *slot; // of tz_net_pin: what tz_net_unpin gives back
};

static tz_net_mutex tz_net_table_lock = TZ_NET_MUTEX_INIT;
// A close that waits for the calls and the woken waits that are counted in its slot (G82): the one that leaves the
// count at exactly TZ_NET_PIN_CLOSING wakes it under the lock.
static tz_net_mutex tz_net_close_lock = TZ_NET_MUTEX_INIT;
static tz_net_cond tz_net_close_idle = TZ_NET_COND_INIT;
static struct tz_net_slot tz_net_chunk0[TZ_NET_CHUNK_SIZE];
static _Atomic(struct tz_net_slot *) tz_net_chunks[TZ_NET_MAX_CHUNKS];
static uint32_t tz_net_allocated_slots = 0;
static uint32_t tz_net_free_head = 0; // the first free 1-based slot, or 0
static int64_t tz_net_generation = 0;

static void tz_net_acquire(void) {
    tz_net_mutex_lock(&tz_net_table_lock);
}

static void tz_net_release(void) {
    tz_net_mutex_unlock(&tz_net_table_lock);
}

static struct tz_net_slot *tz_net_slot_mut(uint32_t index) {
    uint32_t chunk_index = index >> TZ_NET_CHUNK_BITS;
    struct tz_net_slot *chunk = chunk_index == 0
        ? tz_net_chunk0
        : atomic_load_explicit(&tz_net_chunks[chunk_index], memory_order_relaxed);
    return &chunk[index & TZ_NET_CHUNK_MASK];
}

// Opens a slot for `descriptor`: 0 and the handle, or an error number (the descriptor stays the caller's).
static int tz_net_register(tz_net_fd descriptor, int kind, int family, int64_t *handle) {
    int status = 0;
    uint32_t slot_one = 0;
    struct tz_net_slot *entry = NULL;
    tz_net_acquire();
    if (tz_net_free_head != 0) {
        slot_one = tz_net_free_head;
        entry = tz_net_slot_mut(slot_one - 1u);
        tz_net_free_head = entry->next_free;
        entry->next_free = 0;
    } else if (tz_net_allocated_slots >= TZ_NET_MAX_SLOTS) {
        status = TZ_NET_E_MFILE;
    } else {
        uint32_t index = tz_net_allocated_slots;
        uint32_t chunk_index = index >> TZ_NET_CHUNK_BITS;
        struct tz_net_slot *chunk = chunk_index == 0
            ? tz_net_chunk0
            : atomic_load_explicit(&tz_net_chunks[chunk_index], memory_order_relaxed);
        if (chunk == NULL) {
            chunk = (struct tz_net_slot *)malloc(TZ_NET_CHUNK_SIZE * sizeof(struct tz_net_slot));
            if (chunk == NULL) {
                status = TZ_NET_E_NOMEM;
            } else {
                for (uint32_t item = 0; item < TZ_NET_CHUNK_SIZE; item++) {
                    atomic_init(&chunk[item].descriptor, 0);
                    atomic_init(&chunk[item].state, 0);
                    atomic_init(&chunk[item].pins, 0);
                    atomic_init(&chunk[item].waiters, NULL);
                    chunk[item].next_free = 0;
                }
                atomic_store_explicit(&tz_net_chunks[chunk_index], chunk, memory_order_release);
            }
        }
        if (status == 0) {
            tz_net_allocated_slots = index + 1u;
            slot_one = index + 1u;
            entry = &chunk[index & TZ_NET_CHUNK_MASK];
        }
    }
    if (status == 0) {
        tz_net_generation = tz_net_generation >= INT32_MAX ? 1 : tz_net_generation + 1;
        uint64_t packed = ((uint64_t)(uint32_t)tz_net_generation << 32)
            | (((uint64_t)(uint16_t)family & 0xffffu) << 8)
            | ((uint64_t)(uint8_t)kind & 0xffu);
        atomic_store_explicit(&entry->descriptor, (uintptr_t)descriptor, memory_order_release);
        atomic_store_explicit(&entry->state, packed, memory_order_release);
        *handle = (tz_net_generation << 32) | (int64_t)slot_one;
    }
    tz_net_release();
    return status;
}

// The slot that `handle` names, whatever it holds now, without taking `tz_net_table_lock`: NULL for a handle that no
// open ever returned.
static struct tz_net_slot *tz_net_slot_of(int64_t handle) {
    if (handle <= 0) return NULL;
    uint64_t raw = (uint64_t)handle;
    uint32_t slot_one = (uint32_t)(raw & UINT64_C(0xffffffff));
    if (slot_one == 0 || (raw >> 32) == 0) return NULL;
    uint32_t index = slot_one - 1u;
    uint32_t chunk_index = index >> TZ_NET_CHUNK_BITS;
    if (chunk_index >= TZ_NET_MAX_CHUNKS) return NULL;
    struct tz_net_slot *chunk = chunk_index == 0
        ? tz_net_chunk0
        : atomic_load_explicit(&tz_net_chunks[chunk_index], memory_order_acquire);
    if (chunk == NULL) return NULL;
    return &chunk[index & TZ_NET_CHUNK_MASK];
}

// Finds the open socket of `handle` that is of `kind` (0 for any) without taking `tz_net_table_lock`: 1 when found.
// What it finds says that the handle is open; a system call on the descriptor needs tz_net_pin.
static int tz_net_find(int64_t handle, int kind, struct tz_net_socket *found) {
    const struct tz_net_slot *entry = tz_net_slot_of(handle);
    if (entry == NULL) return 0;
    uint64_t generation = (uint64_t)handle >> 32;
    uint64_t s1 = atomic_load_explicit(&entry->state, memory_order_acquire);
    int entry_kind = (int)(s1 & 0xffu);
    if (entry_kind == 0 || (s1 >> 32) != generation || (kind != 0 && entry_kind != kind)) return 0;
    uintptr_t desc = atomic_load_explicit(&entry->descriptor, memory_order_acquire);
    uint64_t s2 = atomic_load_explicit(&entry->state, memory_order_acquire);
    if (s1 != s2) return 0;
    found->descriptor = (tz_net_fd)desc;
    found->kind = entry_kind;
    found->family = (int)((s1 >> 8) & 0xffffu);
    found->generation = (int64_t)generation;
    found->slot = NULL;
    return 1;
}

// Ends one count in a slot: of a call (tz_net_unpin), or of a wait that the close of its handle woke
// (tz_net_wait_end). The last one after the close of the handle wakes the close, which waits for it (G82), and the
// error number of the caller's own system call stays what it was. It needs no P, so a tzroutine may call it inside
// TZ_BLOCKING_ENTER and TZ_BLOCKING_EXIT.
static void tz_net_uncount(struct tz_net_slot *entry) {
    if (atomic_fetch_sub(&entry->pins, 1) - 1 != TZ_NET_PIN_CLOSING) return;
    int error = tz_net_errno();
    tz_net_mutex_lock(&tz_net_close_lock);
    tz_net_cond_wake(&tz_net_close_idle);
    tz_net_mutex_unlock(&tz_net_close_lock);
    tz_net_set_errno(error);
}

static void tz_net_unpin(struct tz_net_socket *pinned) {
    tz_net_uncount(pinned->slot);
}

// Finds the open socket of `handle` like tz_net_find and counts the caller in its slot until tz_net_unpin, without
// taking `tz_net_table_lock`: 1 when found. The count goes in before `state` is read again, and a close stores
// `state` before it reads the count (all four sequentially consistent), so one of the two sees the other: the
// descriptor that this returns stays open, with its number, until tz_net_unpin.
static int tz_net_pin(int64_t handle, int kind, struct tz_net_socket *found) {
    struct tz_net_slot *entry = tz_net_slot_of(handle);
    if (entry == NULL) return 0;
    uint64_t generation = (uint64_t)handle >> 32;
    uint64_t s1 = atomic_load(&entry->state);
    int entry_kind = (int)(s1 & 0xffu);
    if (entry_kind == 0 || (s1 >> 32) != generation || (kind != 0 && entry_kind != kind)) return 0;
    atomic_fetch_add(&entry->pins, 1);
    found->slot = entry;
    if (atomic_load(&entry->state) != s1) {
        // Closed meanwhile, and perhaps open again for another socket, whose close may be waiting for this count.
        tz_net_unpin(found);
        return 0;
    }
    found->descriptor = (tz_net_fd)atomic_load_explicit(&entry->descriptor, memory_order_acquire);
    found->kind = entry_kind;
    found->family = (int)((s1 >> 8) & 0xffffu);
    found->generation = (int64_t)generation;
    return 1;
}

// Makes `handle` dead: its slot and its descriptor when the handle was open, or NULL. The slot stays taken, and the
// descriptor open, until tz_net_close_slot.
static struct tz_net_slot *tz_net_forget(int64_t handle, tz_net_fd *descriptor) {
    if (handle <= 0) return NULL;
    uint64_t raw = (uint64_t)handle;
    uint32_t slot_one = (uint32_t)(raw & UINT64_C(0xffffffff));
    uint64_t generation = raw >> 32;
    if (slot_one == 0 || generation == 0) return NULL;
    struct tz_net_slot *present = NULL;
    tz_net_acquire();
    if (slot_one <= tz_net_allocated_slots) {
        struct tz_net_slot *entry = tz_net_slot_mut(slot_one - 1u);
        uint64_t state = atomic_load_explicit(&entry->state, memory_order_relaxed);
        if ((state & 0xffu) != 0 && (state >> 32) == generation) {
            *descriptor = (tz_net_fd)atomic_load_explicit(&entry->descriptor, memory_order_relaxed);
            atomic_store(&entry->state, 0);
            present = entry;
        }
    }
    tz_net_release();
    return present;
}

// Closes the descriptor of a slot that tz_net_forget returned, after the waits on it were told (tz_net_wake_waiters,
// tz_net_notify_close), and frees the slot: 0, or the error number of the close. While a call is inside a system
// call on the descriptor, or a wait that was woken has not left its poll of it, it waits for them (G82); a tzroutine
// lets its P go meanwhile (TZ08), and they need none to end their counts, so that this goes on with one P. With
// nothing counted it takes no lock for that and makes no system call but the close.
static int tz_net_close_slot(struct tz_net_slot *entry, int64_t handle) {
    atomic_fetch_or(&entry->pins, TZ_NET_PIN_CLOSING);
    uint32_t closing = TZ_NET_PIN_CLOSING;
    int counted = !atomic_compare_exchange_strong(&entry->pins, &closing, 0);
    // The wait for the counts, and a close that can wait itself (a lingering socket): a tzroutine lets its P go.
    TZ_BLOCKING_ENTER();
    if (counted) {
        tz_net_mutex_lock(&tz_net_close_lock);
        for (;;) {
            closing = TZ_NET_PIN_CLOSING;
            if (atomic_compare_exchange_strong(&entry->pins, &closing, 0)) break;
            tz_net_cond_wait(&tz_net_close_idle, &tz_net_close_lock);
        }
        tz_net_mutex_unlock(&tz_net_close_lock);
    }
    tz_net_fd descriptor = (tz_net_fd)atomic_load_explicit(&entry->descriptor, memory_order_relaxed);
    // After EINTR the descriptor state is unspecified, and retrying could close another one.
    int closed = tz_net_close_fd(descriptor);
    int error = closed == 0 ? 0 : tz_net_errno();
    TZ_BLOCKING_EXIT();
    tz_net_acquire();
    entry->next_free = tz_net_free_head;
    tz_net_free_head = (uint32_t)((uint64_t)handle & UINT64_C(0xffffffff));
    tz_net_release();
    return error;
}

// ---- Deadlines and blocking waits ----

// Lazy deadline state (PR11): `tz_net_now()` is not queried when the first non-blocking attempt
// completes the whole call; a partial stream write or retry anchors `deadline` before continuing,
// and a first-attempt wait initializes and reuses the single clock sample.
struct tz_net_timer {
    int64_t timeout_ms; // < 0: no deadline, 0: try once without waiting, > 0: milliseconds
    int64_t deadline;   // -1 until initialized
};

static int64_t tz_net_timer_remaining(struct tz_net_timer *timer) {
    int64_t now = tz_net_now();
    if (timer->deadline < 0) {
        int64_t budget = timer->timeout_ms > (INT64_MAX - now) / INT64_C(1000000)
            ? INT64_MAX - now
            : timer->timeout_ms * INT64_C(1000000);
        timer->deadline = now + budget;
        return budget;
    }
    return timer->deadline - now;
}

// Whether `handle` is still open with `descriptor`. The netpoller asks it under the lock that the close hook takes,
// which a close calls after it has forgotten the handle (TZ08).
static int32_t tz_net_still_open(int64_t handle, intptr_t descriptor) {
    struct tz_net_socket open;
    return tz_net_find(handle, 0, &open) && (intptr_t)open.descriptor == descriptor;
}

// ---- The waits that poll (G83) ----
//
// A wait that the netpoller does not take polls the descriptor itself. The close of the descriptor by another thread
// does not end a poll (macOS, Linux), and a handle that is closed just before the poll leaves it waiting for whichever
// socket has the number by then. So such a wait is in the list of its slot while it polls, and it polls the wake
// channel with the descriptor: one pipe of the process (Windows: one UDP socket that is connected to itself), which is
// readable from the moment a close has taken waits out of the list of its slot until the last of them has left.
// The close stores `state` before it reads `waiters`, and a wait stores `waiters` before it reads `state` (all four
// sequentially consistent, like tz_net_pin): the close sees the wait, or the wait sees the handle closed. A close of
// a socket that nothing waits for in poll reads one pointer and takes no lock. Every wait in poll of the process
// wakes when the channel is readable; the ones that the close did not mean poll again. The close counts each wait
// that it wakes in `pins` of the slot, and the wait ends that count when it has left its poll (G82): the descriptor
// closes after that, so its number is not another socket's while a wait polls it, and no poll holds the socket open
// when the close returns.
struct tz_net_waiter {
    struct tz_net_waiter *next;
    int woken; // a close took it out of the list
};

// Guards the lists, the count, and what is in the channel.
static tz_net_mutex tz_net_wait_lock = TZ_NET_MUTEX_INIT;
static int tz_net_wake_pending = 0;         // the waits that a close woke and that have not left yet
static tz_net_fd tz_net_wake = TZ_NET_NO_FD; // what a wait polls: open from the first wait on, and never closed

#if defined(_WIN32)
// Overlapped, as socket() makes them: Windows runs the calls on a socket that is not one at a time, and the send of
// a close would wait for the poll that it is to end. The port is its own alone, like a listener's: a socket of
// another process that shared it could take the datagram of a wake.
static int tz_net_wake_open(void) {
    SOCKET wake = WSASocketW(AF_INET, SOCK_DGRAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT);
    if (wake == INVALID_SOCKET) return tz_net_errno();
    struct sockaddr_in address;
    int length = (int)sizeof address;
    u_long nonblocking = 1;
    int enable = 1;
    memset(&address, 0, sizeof address);
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (ioctlsocket(wake, FIONBIO, &nonblocking) != 0
        || setsockopt(wake, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (const char *)&enable, sizeof enable) != 0
        || bind(wake, (const struct sockaddr *)&address, (int)sizeof address) != 0
        || getsockname(wake, (struct sockaddr *)&address, &length) != 0
        || connect(wake, (const struct sockaddr *)&address, (int)sizeof address) != 0) {
        int error = tz_net_errno();
        closesocket(wake);
        return error;
    }
    tz_net_wake = wake;
    return 0;
}

static void tz_net_wake_set(void) {
    char byte = 1;
    (void)send(tz_net_wake, &byte, 1, 0);
}

static void tz_net_wake_clear(void) {
    char bytes[8];
    while (recv(tz_net_wake, bytes, (int)sizeof bytes, 0) >= 0) {
    }
}
#else
static int tz_net_wake_write = -1; // the other end of the pipe

static int tz_net_wake_open(void) {
    int ends[2];
#if defined(TZ_NET_ATOMIC_FLAGS)
    if (pipe2(ends, O_CLOEXEC | O_NONBLOCK) != 0) return errno;
#else
    if (pipe(ends) != 0) return errno;
    for (int end = 0; end < 2; end++) {
        if (fcntl(ends[end], F_SETFD, FD_CLOEXEC) != 0 || fcntl(ends[end], F_SETFL, O_NONBLOCK) != 0) {
            int error = errno;
            close(ends[0]);
            close(ends[1]);
            return error;
        }
    }
#endif
    tz_net_wake = ends[0];
    tz_net_wake_write = ends[1];
    return 0;
}

static void tz_net_wake_set(void) {
    while (write(tz_net_wake_write, "", 1) < 0 && errno == EINTR) {
    }
}

static void tz_net_wake_clear(void) {
    char bytes[8];
    for (;;) {
        ssize_t count = read(tz_net_wake, bytes, sizeof bytes);
        if (count <= 0 && !(count < 0 && errno == EINTR)) return;
    }
}
#endif

// Puts `waiter` in the list of the slot of `handle` for one poll: 0 and whether a close is waking other waits right
// now (`busy`: the channel is readable for them), TZ_NET_E_CLOSED when the handle is closed, or the error number of
// a system that could not open the wake channel.
static int tz_net_wait_begin(struct tz_net_slot *entry, int64_t handle, struct tz_net_waiter *waiter, int *busy) {
    tz_net_mutex_lock(&tz_net_wait_lock);
    int error = tz_net_wake == TZ_NET_NO_FD ? tz_net_wake_open() : 0;
    if (error == 0) {
        waiter->woken = 0;
        waiter->next = atomic_load_explicit(&entry->waiters, memory_order_relaxed);
        atomic_store(&entry->waiters, waiter);
        if ((atomic_load(&entry->state) >> 32) != ((uint64_t)handle >> 32)) {
            atomic_store(&entry->waiters, waiter->next);
            error = TZ_NET_E_CLOSED;
        }
        *busy = tz_net_wake_pending > 0;
    }
    tz_net_mutex_unlock(&tz_net_wait_lock);
    return error;
}

// Takes `waiter` out of the list after its poll: 1 when a close of its handle did that already, and then it ends the
// count that the close waits for (G82). `readable` says that the poll found the wake channel readable. When no
// close is waking waits by now, what is in the channel is over (Windows: or it is a datagram that came late, or from
// elsewhere).
static int tz_net_wait_end(struct tz_net_slot *entry, struct tz_net_waiter *waiter, int readable) {
    tz_net_mutex_lock(&tz_net_wait_lock);
    int woken = waiter->woken;
    if (woken) {
        tz_net_wake_pending--;
    } else {
        struct tz_net_waiter *before = atomic_load_explicit(&entry->waiters, memory_order_relaxed);
        if (before == waiter) {
            atomic_store(&entry->waiters, waiter->next);
        } else {
            while (before->next != waiter) before = before->next;
            before->next = waiter->next;
        }
    }
    if ((woken || readable) && tz_net_wake_pending == 0) tz_net_wake_clear();
    tz_net_mutex_unlock(&tz_net_wait_lock);
    if (woken) tz_net_uncount(entry);
    return woken;
}

// Wakes the waits that poll the descriptor of a slot whose handle tz_net_forget has just made dead, and counts each
// in `pins` of the slot until it has left its poll (tz_net_wait_end): tz_net_close_slot waits for them (G82).
static void tz_net_wake_waiters(struct tz_net_slot *entry) {
    if (atomic_load(&entry->waiters) == NULL) return;
    tz_net_mutex_lock(&tz_net_wait_lock);
    struct tz_net_waiter *waiter = atomic_load_explicit(&entry->waiters, memory_order_relaxed);
    atomic_store(&entry->waiters, NULL);
    while (waiter != NULL) {
        struct tz_net_waiter *next = waiter->next;
        waiter->woken = 1;
        atomic_fetch_add(&entry->pins, 1);
        if (tz_net_wake_pending++ == 0) tz_net_wake_set();
        waiter = next;
    }
    tz_net_mutex_unlock(&tz_net_wait_lock);
}

// Waits until the socket can do `events` or the deadline passes: 0 when it can (an error or a hang-up counts, and
// the next call reports it), TZ_NET_E_TIMEDOUT at the deadline, TZ_NET_E_PENDING for a call that must not wait,
// or the error number of poll. An interrupted poll starts again with the time that is left, rounded up to a
// whole millisecond so that the last fraction does not spin. On a tzroutine the scheduler's netpoller waits
// instead, and only the tzroutine waits (TZ08); it leaves the wait to poll when it cannot take it. Either wait
// ends when another thread or tzroutine closes the socket, and does not start when it is closed already: when
// `handle` (0 for none) is no longer open with this descriptor, the result is TZ_NET_E_CLOSED.
static int tz_net_ctx_err(void *ctx) {
    if (ctx == NULL) return 0;
    int32_t (*check)(void *) = atomic_load_explicit(&tsuzuri_net_ctx_status_hook, memory_order_acquire);
    if (check == NULL) return 0;
    int32_t why = check(ctx);
    if (why == 1) return TZ_NET_E_CANCELED;
    if (why != 0) return TZ_NET_E_TIMEDOUT;
    return 0;
}

static int tz_net_wait_ctx(tz_net_fd descriptor, short events, struct tz_net_timer *timer, int64_t handle, void *ctx) {
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return ctx_error;
    if (timer->timeout_ms == 0) return TZ_NET_E_PENDING;
    int32_t (*netpoll)(intptr_t, int32_t, int64_t, int32_t (*)(int64_t, intptr_t), int64_t) =
        ctx == NULL ? atomic_load_explicit(&tsuzuri_net_wait_hook, memory_order_acquire) : NULL;
    int32_t (*netpoll_ctx)(intptr_t, int32_t, int64_t, int32_t (*)(int64_t, intptr_t), int64_t, void *) =
        ctx != NULL ? atomic_load_explicit(&tsuzuri_net_wait_ctx_hook, memory_order_acquire) : NULL;
    for (;;) {
        ctx_error = tz_net_ctx_err(ctx);
        if (ctx_error != 0) return ctx_error;
        int timeout = ctx != NULL ? 5 : -1;
        int64_t remaining = -1;
        if (timer->timeout_ms > 0) {
            remaining = tz_net_timer_remaining(timer);
            if (remaining <= 0) return TZ_NET_E_TIMEDOUT;
            int64_t milliseconds = remaining > INT64_MAX - 999999 ? INT_MAX : (remaining + 999999) / 1000000;
            int cap = milliseconds > INT_MAX ? INT_MAX : (int)milliseconds;
            if (timeout < 0 || cap < timeout) timeout = cap;
        }
        if (netpoll_ctx != NULL) {
            int32_t waited = netpoll_ctx((intptr_t)descriptor, events == TZ_NET_POLL_WRITE, remaining, tz_net_still_open, handle, ctx);
            if (waited == 0) {
                if (handle != 0 && !tz_net_still_open(handle, (intptr_t)descriptor)) return TZ_NET_E_CLOSED;
                return 0;
            }
            if (waited == 1) return TZ_NET_E_TIMEDOUT;
            if (waited == 2) return TZ_NET_E_CANCELED;
            netpoll_ctx = NULL;
        } else if (netpoll != NULL) {
            int32_t waited = netpoll((intptr_t)descriptor, events == TZ_NET_POLL_WRITE, remaining, tz_net_still_open, handle);
            if (waited == 0) {
                if (handle != 0 && !tz_net_still_open(handle, (intptr_t)descriptor)) return TZ_NET_E_CLOSED;
                return 0;
            }
            if (waited == 1) return TZ_NET_E_TIMEDOUT;
            netpoll = NULL;
        }
        // The poll of a handle's socket takes the wake channel too (G83). While a close is waking other waits, the
        // channel is readable for them: this wait polls its descriptor alone, for a millisecond at most, and comes
        // back here. A wait of a socket that has no handle yet (a connect) has no close to hear of.
        struct tz_net_slot *slot = tz_net_slot_of(handle);
        struct tz_net_waiter waiter;
        tz_net_pollfd entries[2];
        size_t watched = 1;
        entries[0].fd = descriptor;
        entries[0].events = events;
        entries[0].revents = 0;
        entries[1].revents = 0;
        if (slot != NULL) {
            int busy = 0;
            int begun = tz_net_wait_begin(slot, handle, &waiter, &busy);
            if (begun != 0) return begun;
            if (busy) {
                if (timeout < 0 || timeout > 1) timeout = 1;
            } else {
                entries[1].fd = tz_net_wake;
                entries[1].events = TZ_NET_POLL_READ;
                watched = 2;
            }
        }
        TZ_BLOCKING_ENTER();
        int ready = tz_net_poll(entries, watched, timeout);
        int error = ready < 0 ? tz_net_errno() : 0;
        // Before the exit, where a tzroutine waits for a P: leaving the list needs none, and until a wait that a
        // close woke has left, the channel is readable for every wait in poll of the process.
        int closed = slot != NULL && tz_net_wait_end(slot, &waiter, ready > 0 && entries[1].revents != 0);
        TZ_BLOCKING_EXIT();
        if (closed) return TZ_NET_E_CLOSED;
        if (ready > 0 && entries[0].revents != 0) return 0;
        if (ready < 0 && error != TZ_NET_E_INTR) return error;
    }
}

// ---- Addresses ----

// A 20-byte address record of a socket address, or all zeros for another family.
static void tz_net_record(unsigned char *record, const struct sockaddr *address) {
    memset(record, 0, TZ_NET_RECORD);
    if (address->sa_family == AF_INET) {
        const struct sockaddr_in *v4 = (const struct sockaddr_in *)address;
        record[0] = 4;
        memcpy(record + 2, &v4->sin_port, 2);
        memcpy(record + 16, &v4->sin_addr, 4);
    } else if (address->sa_family == AF_INET6) {
        const struct sockaddr_in6 *v6 = (const struct sockaddr_in6 *)address;
        record[0] = 6;
        memcpy(record + 2, &v6->sin6_port, 2);
        memcpy(record + 4, &v6->sin6_addr, 16);
    }
}

// A socket address of the scalars that Tsuzuri passes: `meta` is the family flag (bit 16) and the port, and
// `high` and `low` are the first and last 8 bytes of an IPv6 address (`low` alone is an IPv4 address).
static socklen_t tz_net_address(struct sockaddr_storage *storage, int64_t meta, int64_t high, int64_t low) {
    memset(storage, 0, sizeof *storage);
    uint16_t port = (uint16_t)((uint64_t)meta & 0xffff);
    if (((meta >> 16) & 1) == 0) {
        struct sockaddr_in *v4 = (struct sockaddr_in *)storage;
#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__NetBSD__) || defined(__OpenBSD__)
        v4->sin_len = sizeof *v4;
#endif
        v4->sin_family = AF_INET;
        v4->sin_port = htons(port);
        v4->sin_addr.s_addr = htonl((uint32_t)((uint64_t)low & UINT64_C(0xffffffff)));
        return sizeof *v4;
    }
    struct sockaddr_in6 *v6 = (struct sockaddr_in6 *)storage;
#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__NetBSD__) || defined(__OpenBSD__)
    v6->sin6_len = sizeof *v6;
#endif
    v6->sin6_family = AF_INET6;
    v6->sin6_port = htons(port);
    for (int index = 0; index < 8; index++) {
        v6->sin6_addr.s6_addr[index] = (uint8_t)((uint64_t)high >> (56 - 8 * index));
        v6->sin6_addr.s6_addr[8 + index] = (uint8_t)((uint64_t)low >> (56 - 8 * index));
    }
    return sizeof *v6;
}

// ---- Creating sockets ----

// A socket that is non-blocking, closed in a program that this one starts, and quiet when its peer is gone.
// Linux sets the first two when it creates or accepts the socket, and has no SO_NOSIGPIPE; the other systems
// need these calls, and a socket that they accept keeps the listener's non-blocking state. Windows sets
// non-blocking mode and takes the handle out of what a child inherits.
static int tz_net_prepare(tz_net_fd descriptor) {
#if defined(_WIN32)
    u_long enable = 1;
    if (ioctlsocket(descriptor, FIONBIO, &enable) != 0) return -1;
    if (!SetHandleInformation((HANDLE)descriptor, HANDLE_FLAG_INHERIT, 0)) {
        WSASetLastError((int)GetLastError());
        return -1;
    }
#else
    (void)descriptor;
#if !defined(TZ_NET_ATOMIC_FLAGS)
    int flags = fcntl(descriptor, F_GETFD);
    if (flags < 0 || fcntl(descriptor, F_SETFD, flags | FD_CLOEXEC) < 0) return -1;
    flags = fcntl(descriptor, F_GETFL);
    if (flags < 0 || fcntl(descriptor, F_SETFL, flags | O_NONBLOCK) < 0) return -1;
#endif
#if defined(SO_NOSIGPIPE)
    int enable = 1;
    if (setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &enable, sizeof enable) != 0) {
        // GB44: macOS returns EINVAL from setsockopt on a peer-closed Unix socket (or RST TCP socket)
        // even though accept inherited SO_NOSIGPIPE from the listener; only fail when it is off.
        int error = errno;
        int enabled = 0;
        socklen_t size = sizeof enabled;
        if (getsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &enabled, &size) != 0 || enabled == 0) {
            errno = error;
            return -1;
        }
    }
#endif
#endif
    return 0;
}

// A new socket: TZ_NET_NO_FD and the error number of the system on failure. An IPv6 socket never takes IPv4
// connections (IPV6_V6ONLY), so "::" and "0.0.0.0" are separate on every system.
static tz_net_fd tz_net_create(int family, int type) {
#if defined(_WIN32)
    tz_net_fd descriptor = WSASocketW(family, type, 0, NULL, 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT);
#elif defined(TZ_NET_ATOMIC_FLAGS)
    tz_net_fd descriptor = socket(family, type | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
#else
    tz_net_fd descriptor = socket(family, type, 0);
#endif
    if (descriptor == TZ_NET_NO_FD) return TZ_NET_NO_FD;
    int ready = tz_net_prepare(descriptor);
    if (ready == 0 && family == AF_INET6) {
        int enable = 1;
        ready = setsockopt(descriptor, IPPROTO_IPV6, IPV6_V6ONLY, (const char *)&enable, sizeof enable);
    }
#if defined(_WIN32)
    if (ready == 0 && type == SOCK_DGRAM) {
        // Windows reports the ICMP "port unreachable" that follows a send to a closed port as WSAECONNRESET from the next
        // receive on the same socket, even when it is not connected, which no other system does: a server that answered a
        // client that has gone would read a ConnectionReset that belongs to nothing it asked. The request turns that off;
        // if it fails, the receive below still skips such an error, so the failure is not worth refusing the socket for.
        BOOL report = FALSE;
        DWORD returned = 0;
        (void)WSAIoctl(descriptor, SIO_UDP_CONNRESET, &report, sizeof report, NULL, 0, &returned, NULL, NULL);
    }
#endif
    if (ready != 0) {
        int error = tz_net_errno();
        tz_net_close_fd(descriptor);
#if defined(_WIN32)
        WSASetLastError(error);
#else
        errno = error;
#endif
        return TZ_NET_NO_FD;
    }
    return descriptor;
}

// The local address of a socket goes in the first 20 bytes of `records` and `peer` (NULL leaves zeros) in the next
// 20. The peer is the address of a connect's target or the one that accept returned, not read from the socket,
// because a connection that the peer has already reset no longer has a peer name (getpeername fails), but still
// is a connection that was made.
static int tz_net_names(tz_net_fd descriptor, unsigned char *records, const struct sockaddr *peer) {
    struct sockaddr_storage address;
    socklen_t length = sizeof address;
    memset(records, 0, 2 * TZ_NET_RECORD);
    if (getsockname(descriptor, (struct sockaddr *)&address, &length) != 0) return tz_net_errno();
    tz_net_record(records, (const struct sockaddr *)&address);
    if (peer != NULL) tz_net_record(records + TZ_NET_RECORD, peer);
    return 0;
}

// Notifies the netpoller before closing a descriptor that may have waited in it.
static void tz_net_notify_close(tz_net_fd descriptor) {
    void (*closing)(intptr_t) = atomic_load_explicit(&tsuzuri_net_close_hook, memory_order_acquire);
    if (closing != NULL) closing((intptr_t)descriptor);
}

#if defined(__linux__)
// After a successful UDP receive on Linux, re-check a shared armed descriptor so the kernel's
// lockless udp_poll() / skb_queue_splice_tail_init() race on ARM64 cannot strand another waiter (GC22).
static void tz_net_notify_dgram_read(tz_net_fd descriptor) {
    void (*on_read)(intptr_t) = atomic_load_explicit(&tsuzuri_net_dgram_read_hook, memory_order_acquire);
    if (on_read != NULL) on_read((intptr_t)descriptor);
}
#endif

// Closes a handle that nobody has seen yet: the socket whose addresses could not be delivered.
static void tz_net_discard(int64_t handle) {
    tz_net_fd descriptor;
    struct tz_net_slot *entry = tz_net_forget(handle, &descriptor);
    if (entry != NULL) {
        tz_net_notify_close(descriptor);
        (void)tz_net_close_slot(entry, handle);
    }
}

// Registers an open socket and hands the caller its handle and the 40 bytes of addresses; a failure closes the socket.
static int64_t tz_net_publish(struct tz_net_buffer *output, tz_net_fd descriptor, int kind, int family, const struct sockaddr *peer) {
    unsigned char records[2 * TZ_NET_RECORD];
    int error = tz_net_names(descriptor, records, peer);
    int64_t handle = 0;
    if (error == 0) error = tz_net_register(descriptor, kind, family, &handle);
    if (error != 0) {
        tz_net_notify_close(descriptor);
        tz_net_close_fd(descriptor);
        return -tz_net_error(error);
    }
    int64_t status = tz_net_deliver(output, records, sizeof records);
    if (status != 0) {
        tz_net_discard(handle);
        return -status;
    }
    return handle;
}

// ---- Opening, accepting, reading, writing, and closing ----

static int tz_net_listen_socket(tz_net_fd descriptor, int default_backlog, int64_t backlog) {
#if defined(_WIN32)
    if (default_backlog) return listen(descriptor, SOMAXCONN);
    if (backlog <= 200) return listen(descriptor, (int)backlog);
    int clamped = backlog > 65535 ? 65535 : (int)backlog;
    if (listen(descriptor, SOMAXCONN_HINT(clamped)) == 0) return 0;
    return listen(descriptor, SOMAXCONN);
#else
    if (default_backlog) return listen(descriptor, SOMAXCONN > 1024 ? SOMAXCONN : 1024);
    int clamped = backlog > INT_MAX ? INT_MAX : (int)backlog;
    return listen(descriptor, clamped);
#endif
}

// op 0 connects to the address, 1 listens on it (default backlog, no reuse_port), 2 binds a UDP socket to it,
// 3 listens with explicit `backlog` (`timeout` >= 1, no reuse_port), and 4 listens with explicit `backlog` and
// `SO_REUSEPORT` (rejected on Windows where `SO_REUSEADDR` would permit port hijacking).
static int64_t tz_net_open_impl(struct tz_net_buffer *output, int32_t operation, int64_t meta, int64_t high, int64_t low, int64_t timeout, void *ctx) {
    tz_net_clear(output);
    if (operation < 0 || operation > 4) return -tz_net_invalid_input();
    int is_listen = operation == 1 || operation == 3 || operation == 4;
    if ((operation == 3 || operation == 4) && timeout < 1) return -tz_net_invalid_input();
#if defined(_WIN32)
    if (operation == 4) return -tz_net_status(TZ_NET_INVALID_INPUT, WSAENOPROTOOPT);
#elif !defined(SO_REUSEPORT)
    if (operation == 4) return -tz_net_status(TZ_NET_INVALID_INPUT, ENOPROTOOPT);
#endif
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return -tz_net_error(ctx_error);
    int error = tz_net_start();
    if (error != 0) return -tz_net_error(error);
    struct sockaddr_storage target;
    socklen_t length = tz_net_address(&target, meta, high, low);
    int family = target.ss_family;
    tz_net_fd descriptor = tz_net_create(family, operation == 2 ? SOCK_DGRAM : SOCK_STREAM);
    if (descriptor == TZ_NET_NO_FD) return -tz_net_error(tz_net_errno());
    int waited_connect = 0;
    if (operation == 0) {
        if (connect(descriptor, (struct sockaddr *)&target, length) != 0) {
            error = tz_net_errno();
            // An interrupted or slow connect goes on by itself; it is finished when the socket can be written.
            if (TZ_NET_CONNECT_PENDING(error)) {
                struct tz_net_timer timer = {timeout, -1};
                waited_connect = 1;
                error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_WRITE, &timer, 0, ctx);
                if (error == 0) {
                    int pending = 0;
                    socklen_t size = sizeof pending;
                    error = getsockopt(descriptor, SOL_SOCKET, SO_ERROR, (char *)&pending, &size) != 0 ? tz_net_errno() : pending;
                }
            }
        }
    } else {
        int enable = 1;
        // A listener can bind again at once after a restart, but not over a socket that still listens. Windows
        // lets SO_REUSEADDR share a port with a live socket, so it asks for the port exclusively instead.
#if defined(_WIN32)
        if (is_listen && setsockopt(descriptor, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (const char *)&enable, sizeof enable) != 0) error = tz_net_errno();
#else
        if (is_listen && setsockopt(descriptor, SOL_SOCKET, SO_REUSEADDR, &enable, sizeof enable) != 0) error = tz_net_errno();
#if defined(SO_REUSEPORT)
        if (error == 0 && operation == 4 && setsockopt(descriptor, SOL_SOCKET, SO_REUSEPORT, &enable, sizeof enable) != 0) error = tz_net_errno();
#endif
#endif
        if (error == 0 && bind(descriptor, (struct sockaddr *)&target, length) != 0) error = tz_net_errno();
        if (error == 0 && is_listen && tz_net_listen_socket(descriptor, operation == 1, timeout) != 0) error = tz_net_errno();
    }
    if (error != 0) {
        if (waited_connect) tz_net_notify_close(descriptor);
        tz_net_close_fd(descriptor);
        return -tz_net_error(error);
    }
    return tz_net_publish(output, descriptor, operation == 0 ? TZ_NET_STREAM : is_listen ? TZ_NET_LISTENER : TZ_NET_DATAGRAM, family, operation == 0 ? (const struct sockaddr *)&target : NULL);
}

TZ_NET_API int64_t tsuzuri_net_open(struct tz_net_buffer *output, int32_t operation, int64_t meta, int64_t high, int64_t low, int64_t timeout) {
    return tz_net_open_impl(output, operation, meta, high, low, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_open_ctx(struct tz_net_buffer *output, int32_t operation, int64_t meta, int64_t high, int64_t low, void *ctx) {
    return tz_net_open_impl(output, operation, meta, high, low, -1, ctx);
}

#if defined(_WIN32)
typedef struct tz_net_sockaddr_un tz_net_unix_sockaddr;
#else
typedef struct sockaddr_un tz_net_unix_sockaddr;
#endif

static int tz_net_unix_address(tz_net_unix_sockaddr *address, const unsigned char *path, int64_t length) {
    if (length < 1 || path == NULL || (size_t)length >= sizeof address->sun_path || memchr(path, 0, (size_t)length) != NULL) {
        return -1;
    }
    memset(address, 0, sizeof *address);
#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__NetBSD__) || defined(__OpenBSD__)
    address->sun_len = (unsigned char)sizeof *address;
#endif
    address->sun_family = AF_UNIX;
    memcpy(address->sun_path, path, (size_t)length);
    return 0;
}

static int64_t tz_net_publish_unix(tz_net_fd descriptor, int kind) {
    int64_t handle = 0;
    int error = tz_net_register(descriptor, kind, AF_UNIX, &handle);
    if (error != 0) {
        tz_net_notify_close(descriptor);
        tz_net_close_fd(descriptor);
        return -tz_net_error(error);
    }
    return handle;
}

// op 0 connects to a Unix domain stream socket (`timeout` ms or -1), 1 listens on `path` (default backlog),
// and 2 listens on `path` with explicit `backlog` (`timeout` >= 1). Returns a positive handle or negated status.
static int64_t tz_net_open_unix_impl(int32_t operation, const unsigned char *path, int64_t length, int64_t timeout, void *ctx) {
    if (operation < 0 || operation > 2) return -tz_net_invalid_input();
    if (operation == 2 && timeout < 1) return -tz_net_invalid_input();
    tz_net_unix_sockaddr target;
    if (tz_net_unix_address(&target, path, length) != 0) return -tz_net_invalid_input();
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return -tz_net_error(ctx_error);
    int error = tz_net_start();
    if (error != 0) return -tz_net_error(error);
    tz_net_fd descriptor = tz_net_create(AF_UNIX, SOCK_STREAM);
    if (descriptor == TZ_NET_NO_FD) return -tz_net_error(tz_net_errno());
    int waited_connect = 0;
    if (operation == 0) {
        if (connect(descriptor, (struct sockaddr *)&target, (socklen_t)sizeof target) != 0) {
            error = tz_net_errno();
            if (TZ_NET_CONNECT_PENDING(error)) {
                struct tz_net_timer timer = {timeout, -1};
                waited_connect = 1;
                error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_WRITE, &timer, 0, ctx);
                if (error == 0) {
                    int pending = 0;
                    socklen_t size = sizeof pending;
                    error = getsockopt(descriptor, SOL_SOCKET, SO_ERROR, (char *)&pending, &size) != 0 ? tz_net_errno() : pending;
                }
            }
#if defined(_WIN32)
            // Winsock AF_UNIX reports WSAECONNREFUSED both when the socket path does not exist and when a
            // stale socket file has no listener; check the filesystem path so missing paths report NotFound.
            if (error == TZ_NET_E_CONNREFUSED) {
                wchar_t wide[128];
                int wn = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, target.sun_path, -1, wide, 128);
                if (wn > 0 && GetFileAttributesW(wide) == INVALID_FILE_ATTRIBUTES) {
                    DWORD ferr = GetLastError();
                    if (ferr == ERROR_FILE_NOT_FOUND || ferr == ERROR_PATH_NOT_FOUND) error = (int)ferr;
                }
            }
#endif
        }
    } else {
        if (bind(descriptor, (struct sockaddr *)&target, (socklen_t)sizeof target) != 0) {
            error = tz_net_errno();
#if defined(_WIN32)
            if (error != TZ_NET_E_ADDRINUSE && error != TZ_NET_E_ACCES) {
                wchar_t wide[128];
                int wn = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, target.sun_path, -1, wide, 128);
                if (wn > 0 && GetFileAttributesW(wide) == INVALID_FILE_ATTRIBUTES) {
                    DWORD ferr = GetLastError();
                    if (ferr == ERROR_PATH_NOT_FOUND) error = (int)ferr;
                }
            }
#endif
        }
        if (error == 0 && tz_net_listen_socket(descriptor, operation == 1, timeout) != 0) error = tz_net_errno();
    }
    if (error != 0) {
        if (waited_connect) tz_net_notify_close(descriptor);
        tz_net_close_fd(descriptor);
        return -tz_net_error(error);
    }
    return tz_net_publish_unix(descriptor, operation == 0 ? TZ_NET_UNIX_STREAM : TZ_NET_UNIX_LISTENER);
}

TZ_NET_API int64_t tsuzuri_net_open_unix(int32_t operation, const unsigned char *path, int64_t length, int64_t timeout) {
    return tz_net_open_unix_impl(operation, path, length, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_open_unix_ctx(int32_t operation, const unsigned char *path, int64_t length, void *ctx) {
    return tz_net_open_unix_impl(operation, path, length, -1, ctx);
}

// An error of accept that belongs to a connection that is gone, not to the listener: the peer gave it up before this call
// took it, and the next connection is the answer. That is ECONNABORTED everywhere; Windows says WSAECONNRESET for a
// connection that the peer has reset (a client that connects and resets at once would end every accept loop otherwise).
#if defined(_WIN32)
#define TZ_NET_GONE_BEFORE_ACCEPT(error) ((error) == TZ_NET_E_CONNABORTED || (error) == TZ_NET_E_CONNRESET)
#else
#define TZ_NET_GONE_BEFORE_ACCEPT(error) ((error) == TZ_NET_E_CONNABORTED)
#endif

static int64_t tz_net_accept_impl(struct tz_net_buffer *output, int64_t handle, int64_t timeout, void *ctx) {
    tz_net_clear(output);
    struct tz_net_socket listener;
    if (!tz_net_find(handle, TZ_NET_LISTENER, &listener)) return -tz_net_bad_handle();
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return -tz_net_error(ctx_error);
    struct tz_net_timer timer = {timeout, -1};
    struct sockaddr_storage peer;
    for (;;) {
        socklen_t peer_length = sizeof peer;
        if (!tz_net_pin(handle, 0, &listener)) return -tz_net_bad_handle();
#if defined(TZ_NET_ATOMIC_FLAGS)
        tz_net_fd descriptor = accept4(listener.descriptor, (struct sockaddr *)&peer, &peer_length, SOCK_CLOEXEC | SOCK_NONBLOCK);
#else
        tz_net_fd descriptor = accept(listener.descriptor, (struct sockaddr *)&peer, &peer_length);
#endif
        tz_net_unpin(&listener);
        if (descriptor != TZ_NET_NO_FD) {
            if (tz_net_prepare(descriptor) == 0) {
                return tz_net_publish(output, descriptor, TZ_NET_STREAM, listener.family, (const struct sockaddr *)&peer);
            }
            int error = tz_net_errno();
            tz_net_close_fd(descriptor);
            if (!TZ_NET_GONE_BEFORE_ACCEPT(error)) return -tz_net_error(error);
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return -tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) return -tz_net_error(TZ_NET_E_TIMEDOUT);
            continue;
        }
        int error = tz_net_errno();
        // A connection that the peer gave up before this call is not an error for the next one.
        if (error == TZ_NET_E_INTR || TZ_NET_GONE_BEFORE_ACCEPT(error)) {
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return -tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) return -tz_net_error(TZ_NET_E_TIMEDOUT);
            continue;
        }
        if (!TZ_NET_WOULD_BLOCK(error)) return -tz_net_error(error);
        error = tz_net_wait_ctx(listener.descriptor, TZ_NET_POLL_READ, &timer, handle, ctx);
        if (error != 0) return -tz_net_error(error);
    }
}

// Takes a connection from a listener, waiting at most `timeout` milliseconds (-1: for one; 0: not at all, and
// -TZ_NET_PENDING when none is waiting). A handle and the local and peer address records, or the negated status.
TZ_NET_API int64_t tsuzuri_net_accept(struct tz_net_buffer *output, int64_t handle, int64_t timeout) {
    return tz_net_accept_impl(output, handle, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_accept_ctx(struct tz_net_buffer *output, int64_t handle, void *ctx) {
    return tz_net_accept_impl(output, handle, -1, ctx);
}

static int64_t tz_net_accept_unix_impl(int64_t handle, int64_t timeout, void *ctx) {
    struct tz_net_socket listener;
    if (!tz_net_find(handle, TZ_NET_UNIX_LISTENER, &listener)) return -tz_net_bad_handle();
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return -tz_net_error(ctx_error);
    struct tz_net_timer timer = {timeout, -1};
    struct sockaddr_storage peer;
    for (;;) {
        socklen_t peer_length = sizeof peer;
        if (!tz_net_pin(handle, 0, &listener)) return -tz_net_bad_handle();
#if defined(TZ_NET_ATOMIC_FLAGS)
        tz_net_fd descriptor = accept4(listener.descriptor, (struct sockaddr *)&peer, &peer_length, SOCK_CLOEXEC | SOCK_NONBLOCK);
#else
        tz_net_fd descriptor = accept(listener.descriptor, (struct sockaddr *)&peer, &peer_length);
#endif
        tz_net_unpin(&listener);
        if (descriptor != TZ_NET_NO_FD) {
            if (tz_net_prepare(descriptor) == 0) {
                return tz_net_publish_unix(descriptor, TZ_NET_UNIX_STREAM);
            }
            int error = tz_net_errno();
            tz_net_close_fd(descriptor);
            if (!TZ_NET_GONE_BEFORE_ACCEPT(error)) return -tz_net_error(error);
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return -tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) return -tz_net_error(TZ_NET_E_TIMEDOUT);
            continue;
        }
        int error = tz_net_errno();
        if (error == TZ_NET_E_INTR || TZ_NET_GONE_BEFORE_ACCEPT(error)) {
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return -tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) return -tz_net_error(TZ_NET_E_TIMEDOUT);
            continue;
        }
        if (!TZ_NET_WOULD_BLOCK(error)) return -tz_net_error(error);
        error = tz_net_wait_ctx(listener.descriptor, TZ_NET_POLL_READ, &timer, handle, ctx);
        if (error != 0) return -tz_net_error(error);
    }
}

TZ_NET_API int64_t tsuzuri_net_accept_unix(int64_t handle, int64_t timeout) {
    return tz_net_accept_unix_impl(handle, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_accept_unix_ctx(int64_t handle, void *ctx) {
    return tz_net_accept_unix_impl(handle, -1, ctx);
}

// One receive on a stream into `buffer`: the count, or -1 and the error number.
// Clamps to TZ_NET_MAX_RECV (1 GiB <= INT_MAX) so slices larger than INT_MAX never truncate on
// Windows or fail with EINVAL on macOS / Linux MAX_RW_COUNT.
static int64_t tz_net_receive(tz_net_fd descriptor, unsigned char *buffer, size_t length) {
    size_t chunk = length > (size_t)TZ_NET_MAX_RECV ? (size_t)TZ_NET_MAX_RECV : length;
#if defined(_WIN32)
    int count = recv(descriptor, (char *)buffer, (int)chunk, 0);
    return count == SOCKET_ERROR ? -1 : count;
#else
    return (int64_t)recv(descriptor, buffer, chunk, 0);
#endif
}

// Delivers `count` bytes that were received into `buffer`, which holds `capacity` bytes of Tsuzuri memory when
// it is not the stack (`owned`); the bytes are the result as they are, or an exact copy.
static int64_t tz_net_finish_read(struct tz_net_buffer *output, unsigned char *buffer, int owned, int64_t capacity, size_t count) {
    if (!owned) return tz_net_deliver(output, buffer, count);
    if (count == 0) {
        tsuzuri_free(buffer);
        tz_net_clear(output);
        return 0;
    }
    if ((int64_t)count == capacity) {
        output->data = buffer;
        output->length = (int64_t)count;
        return 0;
    }
    int64_t status = tz_net_deliver(output, buffer, count);
    tsuzuri_free(buffer);
    return status;
}

// One datagram into `buffer` and its source into `source`: the count, or -1 and the error number. A datagram
// that does not fit is consumed, and reported as truncated by `*truncated` (POSIX) or by the error (Windows).
static int64_t tz_net_receive_from(tz_net_fd descriptor, unsigned char *buffer, size_t capacity, struct sockaddr_storage *source, int *truncated) {
    *truncated = 0;
#if defined(_WIN32)
    int source_length = sizeof *source;
    int count = recvfrom(descriptor, (char *)buffer, (int)capacity, 0, (struct sockaddr *)source, &source_length);
    return count == SOCKET_ERROR ? -1 : count;
#else
    struct iovec vector;
    struct msghdr message;
    memset(&message, 0, sizeof message);
    vector.iov_base = buffer;
    vector.iov_len = capacity;
    message.msg_name = source;
    message.msg_namelen = sizeof *source;
    message.msg_iov = &vector;
    message.msg_iovlen = 1;
    ssize_t count = recvmsg(descriptor, &message, 0);
    *truncated = count >= 0 && (message.msg_flags & MSG_TRUNC) != 0;
    return (int64_t)count;
#endif
}

// A datagram: its source address record, then its bytes. A datagram longer than `maximum` is consumed and EMSGSIZE.
static int64_t tz_net_receive_datagram(struct tz_net_buffer *output, tz_net_fd descriptor, int64_t maximum, int64_t timeout, int64_t handle, void *ctx) {
    // No datagram is longer than 65,535 bytes, so a bigger buffer never fills.
    size_t capacity = maximum < TZ_NET_MAX_DATAGRAM ? (size_t)maximum : TZ_NET_MAX_DATAGRAM;
    unsigned char packet[TZ_NET_RECORD + TZ_NET_MAX_DATAGRAM];
    struct tz_net_timer timer = {timeout, -1};
    for (;;) {
        struct sockaddr_storage source;
        int truncated;
        struct tz_net_socket pinned;
        if (!tz_net_pin(handle, 0, &pinned)) return tz_net_bad_handle();
        int64_t count = tz_net_receive_from(pinned.descriptor, packet + TZ_NET_RECORD, capacity, &source, &truncated);
#if defined(__linux__)
        if (count >= 0) tz_net_notify_dgram_read(pinned.descriptor);
#endif
        tz_net_unpin(&pinned);
        if (count >= 0) {
            if (truncated) return tz_net_error(TZ_NET_E_MSGSIZE);
            tz_net_record(packet, (const struct sockaddr *)&source);
            return tz_net_deliver(output, packet, TZ_NET_RECORD + (size_t)count);
        }
        int error = tz_net_errno();
        if (error == TZ_NET_E_INTR) {
            int ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) return tz_net_error(TZ_NET_E_TIMEDOUT);
            continue;
        }
#if defined(_WIN32)
        // The report of an earlier send to a closed port (see tz_net_create): it says nothing about this receive, so it is
        // skipped, and the datagram that is there, or the wait, comes next.
        if (error == TZ_NET_E_CONNRESET) {
            int ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) return tz_net_error(TZ_NET_E_TIMEDOUT);
            continue;
        }
#endif
        if (!TZ_NET_WOULD_BLOCK(error)) return tz_net_error(error);
        error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_READ, &timer, handle, ctx);
        if (error != 0) return tz_net_error(error);
    }
}

// What has arrived on a stream, at most `maximum` bytes, none at the end of the stream. A small read lands on
// the stack and is copied exactly; a big one lands in the memory it is delivered in.
static int64_t tz_net_receive_stream(struct tz_net_buffer *output, tz_net_fd descriptor, int64_t maximum, int64_t timeout, int64_t handle, void *ctx) {
    unsigned char stack[TZ_NET_STACK_READ];
    int owned = maximum > TZ_NET_STACK_READ;
    unsigned char *buffer = owned ? tsuzuri_alloc(maximum) : stack;
    struct tz_net_timer timer = {timeout, -1};
    for (;;) {
        struct tz_net_socket pinned;
        if (!tz_net_pin(handle, 0, &pinned)) {
            if (owned) tsuzuri_free(buffer);
            return tz_net_bad_handle();
        }
        int64_t count = tz_net_receive(pinned.descriptor, buffer, (size_t)maximum);
        tz_net_unpin(&pinned);
        if (count >= 0) return tz_net_finish_read(output, buffer, owned, maximum, (size_t)count);
        int error = tz_net_errno();
        if (error == TZ_NET_E_INTR) {
            int ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) {
                if (owned) tsuzuri_free(buffer);
                return tz_net_error(ctx_error);
            }
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) {
                if (owned) tsuzuri_free(buffer);
                return tz_net_error(TZ_NET_E_TIMEDOUT);
            }
            continue;
        }
        if (TZ_NET_WOULD_BLOCK(error)) error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_READ, &timer, handle, ctx);
        if (error != 0) {
            if (handle != 0 && !tz_net_still_open(handle, (intptr_t)descriptor)) error = TZ_NET_E_CLOSED;
            if (owned) tsuzuri_free(buffer);
            return tz_net_error(error);
        }
    }
}

static int64_t tz_net_read_impl(struct tz_net_buffer *output, int32_t operation, int64_t handle, int64_t maximum, int64_t timeout, void *ctx) {
    tz_net_clear(output);
    if ((operation < 0 || operation > 2) || maximum < 1 || maximum > TZ_NET_MAX_READ) return tz_net_invalid_input();
    int expected = operation == 0 ? TZ_NET_STREAM : operation == 1 ? TZ_NET_DATAGRAM : TZ_NET_UNIX_STREAM;
    struct tz_net_socket socket_entry;
    if (!tz_net_find(handle, expected, &socket_entry)) return tz_net_bad_handle();
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return tz_net_error(ctx_error);
    return operation == 1 ? tz_net_receive_datagram(output, socket_entry.descriptor, maximum, timeout, handle, ctx)
                          : tz_net_receive_stream(output, socket_entry.descriptor, maximum, timeout, handle, ctx);
}

// op 0 receives from a TCP stream, op 1 receives one datagram, op 2 receives from a Unix stream.
TZ_NET_API int64_t tsuzuri_net_read(struct tz_net_buffer *output, int32_t operation, int64_t handle, int64_t maximum, int64_t timeout) {
    return tz_net_read_impl(output, operation, handle, maximum, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_read_ctx(struct tz_net_buffer *output, int32_t operation, int64_t handle, int64_t maximum, void *ctx) {
    return tz_net_read_impl(output, operation, handle, maximum, -1, ctx);
}

static int64_t tz_net_read_into_impl(int64_t handle, unsigned char *buffer, int64_t length, int64_t timeout, void *ctx) {
    if (length < 0) return -tz_net_invalid_input();
    struct tz_net_socket socket_entry;
    if (!tz_net_find(handle, 0, &socket_entry)
        || (socket_entry.kind != TZ_NET_STREAM && socket_entry.kind != TZ_NET_UNIX_STREAM)) {
        return -tz_net_bad_handle();
    }
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return -tz_net_error(ctx_error);
    if (length == 0) return 0;
    if (buffer == NULL) return -tz_net_invalid_input();
    size_t cap = length > TZ_NET_MAX_RECV ? (size_t)TZ_NET_MAX_RECV : (size_t)length;
    struct tz_net_timer timer = {timeout, -1};
    for (;;) {
        if (!tz_net_pin(handle, 0, &socket_entry)) return -tz_net_bad_handle();
        int64_t count = tz_net_receive(socket_entry.descriptor, buffer, cap);
        tz_net_unpin(&socket_entry);
        if (count >= 0) return count;
        int error = tz_net_errno();
        if (error == TZ_NET_E_INTR) {
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return -tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) {
                return -tz_net_error(TZ_NET_E_TIMEDOUT);
            }
            continue;
        }
        if (TZ_NET_WOULD_BLOCK(error)) error = tz_net_wait_ctx(socket_entry.descriptor, TZ_NET_POLL_READ, &timer, handle, ctx);
        if (error != 0) {
            if (handle != 0 && !tz_net_still_open(handle, (intptr_t)socket_entry.descriptor)) error = TZ_NET_E_CLOSED;
            return -tz_net_error(error);
        }
    }
}

// Receives from a stream directly into caller-owned `buffer` (up to `length` bytes) with zero heap
// allocations and zero intermediate copies (E22). Returns bytes read (>= 0; 0 on EOF or when
// `length == 0` on an open stream) or the negated status (< 0) on failure.
TZ_NET_API int64_t tsuzuri_net_read_into(int64_t handle, unsigned char *buffer, int64_t length, int64_t timeout) {
    return tz_net_read_into_impl(handle, buffer, length, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_read_into_ctx(int64_t handle, unsigned char *buffer, int64_t length, void *ctx) {
    return tz_net_read_into_impl(handle, buffer, length, -1, ctx);
}

// Sends `length` bytes of a stream once: the count, or -1 and the error number.
static int64_t tz_net_send_stream(tz_net_fd descriptor, const unsigned char *data, size_t length) {
#if defined(_WIN32)
    int count = send(descriptor, (const char *)data, length > INT_MAX ? INT_MAX : (int)length, 0);
    return count == SOCKET_ERROR ? -1 : count;
#else
    return (int64_t)send(descriptor, data, length, TZ_NET_SEND_FLAGS);
#endif
}

// Sends one datagram: 0 or -1 and the error number.
static int tz_net_send_datagram(tz_net_fd descriptor, const unsigned char *data, size_t length, const struct sockaddr *target, socklen_t size) {
#if defined(_WIN32)
    return sendto(descriptor, (const char *)data, (int)length, TZ_NET_SEND_FLAGS, target, size) == SOCKET_ERROR ? -1 : 0;
#else
    return sendto(descriptor, data, length, TZ_NET_SEND_FLAGS, target, size) < 0 ? -1 : 0;
#endif
}

static int64_t tz_net_write_impl(int32_t operation, int64_t handle, const unsigned char *data, int64_t length, int64_t meta, int64_t high, int64_t low, int64_t timeout, void *ctx) {
    if ((operation < 0 || operation > 2) || length < 0) return tz_net_invalid_input();
    int expected = operation == 0 ? TZ_NET_STREAM : operation == 1 ? TZ_NET_DATAGRAM : TZ_NET_UNIX_STREAM;
    struct tz_net_socket socket_entry;
    if (!tz_net_find(handle, expected, &socket_entry)) return tz_net_bad_handle();
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return tz_net_error(ctx_error);
    tz_net_fd descriptor = socket_entry.descriptor;
    if (operation == 1) {
        if (length > TZ_NET_MAX_DATAGRAM) return tz_net_error(TZ_NET_E_MSGSIZE);
        struct sockaddr_storage target;
        socklen_t size = tz_net_address(&target, meta, high, low);
        struct tz_net_timer timer = {-1, -1};
        for (;;) {
            if (!tz_net_pin(handle, 0, &socket_entry)) return tz_net_bad_handle();
            int failed = tz_net_send_datagram(descriptor, data, (size_t)length, (struct sockaddr *)&target, size);
            tz_net_unpin(&socket_entry);
            if (failed == 0) return 0;
            int error = tz_net_errno();
            if (error == TZ_NET_E_INTR) {
                ctx_error = tz_net_ctx_err(ctx);
                if (ctx_error != 0) return tz_net_error(ctx_error);
                continue;
            }
            if (!TZ_NET_WOULD_BLOCK(error)) return tz_net_error(error);
            error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_WRITE, &timer, handle, ctx);
            if (error != 0) return tz_net_error(error);
        }
    }
    struct tz_net_timer timer = {timeout, -1};
    int64_t sent = 0;
    while (sent < length) {
        int64_t chunk = length - sent < TZ_NET_MAX_SEND ? length - sent : TZ_NET_MAX_SEND;
        if (!tz_net_pin(handle, 0, &socket_entry)) return tz_net_bad_handle();
        int64_t count = tz_net_send_stream(descriptor, data + sent, (size_t)chunk);
        tz_net_unpin(&socket_entry);
        if (count > 0) {
            sent += count;
            if (sent < length) {
                ctx_error = tz_net_ctx_err(ctx);
                if (ctx_error != 0) return tz_net_error(ctx_error);
                if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) {
                    return tz_net_error(TZ_NET_E_TIMEDOUT);
                }
            }
            continue;
        }
        int error = count < 0 ? tz_net_errno() : TZ_NET_E_WOULDBLOCK;
        if (error == TZ_NET_E_INTR) {
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) return tz_net_error(ctx_error);
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) {
                return tz_net_error(TZ_NET_E_TIMEDOUT);
            }
            continue;
        }
        if (!TZ_NET_WOULD_BLOCK(error)) return tz_net_error(error);
        error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_WRITE, &timer, handle, ctx);
        if (error != 0) return tz_net_error(error);
    }
    return 0;
}

// op 0 sends all of `data` on a stream, however many sends that takes, within `timeout` milliseconds (-1: no
// limit) for the whole call. op 1 sends `data` as one datagram to the address (the timeout does not apply).
TZ_NET_API int64_t tsuzuri_net_write(int32_t operation, int64_t handle, const unsigned char *data, int64_t length, int64_t meta, int64_t high, int64_t low, int64_t timeout) {
    return tz_net_write_impl(operation, handle, data, length, meta, high, low, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_write_ctx(int32_t operation, int64_t handle, const unsigned char *data, int64_t length, int64_t meta, int64_t high, int64_t low, void *ctx) {
    return tz_net_write_impl(operation, handle, data, length, meta, high, low, -1, ctx);
}

// Scatter-gather stream write (E23): `operation` 0 is TZ_NET_STREAM, 1 is TZ_NET_UNIX_STREAM.
// POSIX uses `sendmsg` with `MSG_NOSIGNAL` (+ `SO_NOSIGPIPE` on macOS) so peer disconnect never raises SIGPIPE;
// Windows uses `WSASend`. Keeps a 16-entry stack vector and allocates up to TZ_NET_MAX_IOV only for larger batches.
static int64_t tz_net_write_vectored_impl(int32_t operation, int64_t handle, const struct tz_net_buffer *chunks, int64_t chunk_count, int64_t timeout, void *ctx) {
    if ((operation != 0 && operation != 1) || chunk_count < 0) return tz_net_invalid_input();
    struct tz_net_socket socket_entry;
    if (!tz_net_find(handle, operation == 0 ? TZ_NET_STREAM : TZ_NET_UNIX_STREAM, &socket_entry)) return tz_net_bad_handle();
    int ctx_error = tz_net_ctx_err(ctx);
    if (ctx_error != 0) return tz_net_error(ctx_error);
    if (chunk_count == 0) return 0;
    if (chunks == NULL) return tz_net_invalid_input();

    size_t non_empty = 0;
    for (int64_t i = 0; i < chunk_count; i++) {
        if (chunks[i].length < 0 || (chunks[i].length > 0 && chunks[i].data == NULL)) return tz_net_invalid_input();
        if (chunks[i].length > 0) non_empty++;
    }
    if (non_empty == 0) return 0;

    tz_net_fd descriptor = socket_entry.descriptor;
    struct tz_net_timer timer = {timeout, -1};
#if defined(_WIN32)
    WSABUF stack_vecs[TZ_NET_STACK_IOV];
    WSABUF *heap_vecs = NULL;
    size_t vec_cap = TZ_NET_STACK_IOV;
    if (non_empty > TZ_NET_STACK_IOV) {
        size_t want = non_empty < (size_t)TZ_NET_MAX_IOV ? non_empty : (size_t)TZ_NET_MAX_IOV;
        heap_vecs = (WSABUF *)malloc(want * sizeof(WSABUF));
        if (heap_vecs != NULL) vec_cap = want;
    }
    WSABUF *vecs = heap_vecs != NULL ? heap_vecs : stack_vecs;
#else
    struct iovec stack_vecs[TZ_NET_STACK_IOV];
    struct iovec *heap_vecs = NULL;
    size_t vec_cap = TZ_NET_STACK_IOV;
    if (non_empty > TZ_NET_STACK_IOV) {
        size_t want = non_empty < (size_t)TZ_NET_MAX_IOV ? non_empty : (size_t)TZ_NET_MAX_IOV;
        heap_vecs = (struct iovec *)malloc(want * sizeof(struct iovec));
        if (heap_vecs != NULL) vec_cap = want;
    }
    struct iovec *vecs = heap_vecs != NULL ? heap_vecs : stack_vecs;
#endif

    size_t idx = 0;
    size_t off = 0;
    while (idx < (size_t)chunk_count && chunks[idx].length == 0) idx++;
    int64_t status = 0;

    while (idx < (size_t)chunk_count) {
        size_t k = 0;
        size_t batch_bytes = 0;
        size_t scan = idx;
        size_t scan_off = off;
        while (scan < (size_t)chunk_count && k < vec_cap && batch_bytes < (size_t)TZ_NET_MAX_SEND) {
            size_t avail = (size_t)chunks[scan].length - scan_off;
            if (avail > 0) {
                size_t room = (size_t)TZ_NET_MAX_SEND - batch_bytes;
                size_t take = avail < room ? avail : room;
#if defined(_WIN32)
                vecs[k].buf = (CHAR *)(chunks[scan].data + scan_off);
                vecs[k].len = (ULONG)take;
#else
                vecs[k].iov_base = (void *)(chunks[scan].data + scan_off);
                vecs[k].iov_len = take;
#endif
                batch_bytes += take;
                k++;
                if (take < avail) break;
            }
            scan++;
            scan_off = 0;
        }

        if (!tz_net_pin(handle, 0, &socket_entry)) {
            status = tz_net_bad_handle();
            break;
        }
#if defined(_WIN32)
        DWORD sent_now = 0;
        int rc = WSASend(descriptor, vecs, (DWORD)k, &sent_now, 0, NULL, NULL);
        int64_t count = rc == SOCKET_ERROR ? -1 : (int64_t)sent_now;
#else
        struct msghdr message;
        memset(&message, 0, sizeof message);
        message.msg_iov = vecs;
        message.msg_iovlen = k;
        int64_t count = (int64_t)sendmsg(descriptor, &message, TZ_NET_SEND_FLAGS);
#endif
        tz_net_unpin(&socket_entry);
        if (count > 0) {
            size_t rem = (size_t)count;
            while (idx < (size_t)chunk_count) {
                size_t avail = (size_t)chunks[idx].length - off;
                if (avail == 0) {
                    idx++;
                    off = 0;
                    continue;
                }
                if (rem < avail) {
                    off += rem;
                    break;
                }
                rem -= avail;
                idx++;
                off = 0;
            }
            while (idx < (size_t)chunk_count && chunks[idx].length == 0) {
                idx++;
                off = 0;
            }
            if (idx < (size_t)chunk_count) {
                ctx_error = tz_net_ctx_err(ctx);
                if (ctx_error != 0) {
                    status = tz_net_error(ctx_error);
                    break;
                }
                if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) {
                    status = tz_net_error(TZ_NET_E_TIMEDOUT);
                    break;
                }
            }
            continue;
        }
        int error = count < 0 ? tz_net_errno() : TZ_NET_E_WOULDBLOCK;
        if (error == TZ_NET_E_INTR) {
            ctx_error = tz_net_ctx_err(ctx);
            if (ctx_error != 0) {
                status = tz_net_error(ctx_error);
                break;
            }
            if (timer.timeout_ms > 0 && tz_net_timer_remaining(&timer) <= 0) {
                status = tz_net_error(TZ_NET_E_TIMEDOUT);
                break;
            }
            continue;
        }
        if (!TZ_NET_WOULD_BLOCK(error)) {
            status = tz_net_error(error);
            break;
        }
        error = tz_net_wait_ctx(descriptor, TZ_NET_POLL_WRITE, &timer, handle, ctx);
        if (error != 0) {
            status = tz_net_error(error);
            break;
        }
    }

    if (heap_vecs != NULL) free(heap_vecs);
    return status;
}

TZ_NET_API int64_t tsuzuri_net_write_vectored(int32_t operation, int64_t handle, const struct tz_net_buffer *chunks, int64_t chunk_count, int64_t timeout) {
    return tz_net_write_vectored_impl(operation, handle, chunks, chunk_count, timeout, NULL);
}

TZ_NET_API int64_t tsuzuri_net_write_vectored_ctx(int32_t operation, int64_t handle, const struct tz_net_buffer *chunks, int64_t chunk_count, void *ctx) {
    return tz_net_write_vectored_impl(operation, handle, chunks, chunk_count, -1, ctx);
}

// ---- Sending a file (E26) ----

#if defined(_WIN32)
// TransmitFile is an extension of the socket's provider, asked for with WSAID_TRANSMITFILE: no import of mswsock.
typedef BOOL(WINAPI *tz_net_transmit_file)(SOCKET, HANDLE, DWORD, DWORD, LPOVERLAPPED, void *, DWORD);
typedef HANDLE tz_net_file;
#else
typedef int tz_net_file;
#endif

struct tz_net_file_send {
    tz_net_fd descriptor;
    int64_t handle;
    tz_net_file file;
    struct tz_net_timer timer;
#if defined(_WIN32)
    tz_net_transmit_file transmit;
    HANDLE done;
#endif
};

// Reads up to `room` bytes of the file at `position` into `buffer`, wherever the file's own position is: 0 and
// the count (0 at the end of the file), or the error number.
static int tz_net_file_read_at(tz_net_file file, unsigned char *buffer, size_t room, int64_t position, size_t *count) {
#if defined(_WIN32)
    OVERLAPPED at;
    memset(&at, 0, sizeof at);
    at.Offset = (DWORD)((uint64_t)position & UINT64_C(0xffffffff));
    at.OffsetHigh = (DWORD)((uint64_t)position >> 32);
    DWORD received = 0;
    TZ_BLOCKING_ENTER();
    BOOL read = ReadFile(file, buffer, (DWORD)room, &received, &at);
    int error = read ? 0 : (int)GetLastError();
    TZ_BLOCKING_EXIT();
    if (error == ERROR_HANDLE_EOF) {
        error = 0;
        received = 0;
    }
    *count = (size_t)received;
    return error;
#else
    TZ_BLOCKING_ENTER();
    ssize_t received = pread(file, buffer, room, (off_t)position);
    int error = received < 0 ? errno : 0;
    TZ_BLOCKING_EXIT();
    *count = received < 0 ? 0 : (size_t)received;
    return error;
#endif
}

#if defined(__linux__)
// sendfile takes no MSG_NOSIGNAL, so a peer that is gone would raise SIGPIPE: the signal is blocked on this thread
// for the call and, when the call raised it, taken off again, as os.c does for a write to a closed pipe. The
// disposition of the process stays as it is. The call also raises it when it returns a count: it sends in pieces,
// and a piece that finds the peer gone after an earlier one went out ends the call with what was sent. So every
// call that did not send all of `count` may have raised it.
static ssize_t tz_net_sendfile_quiet(int descriptor, int file, off_t *position, size_t count) {
    sigset_t pipe_mask, previous_mask, pending;
    sigemptyset(&pipe_mask);
    sigaddset(&pipe_mask, SIGPIPE);
    int blocked = pthread_sigmask(SIG_BLOCK, &pipe_mask, &previous_mask) == 0;
    int had_pending = 0;
    if (blocked) {
        sigemptyset(&pending);
        had_pending = sigpending(&pending) == 0 && sigismember(&pending, SIGPIPE) == 1;
    }
    ssize_t moved = sendfile(descriptor, file, position, count);
    int error = errno;
    if (blocked) {
        if ((moved < 0 ? error == EPIPE : (size_t)moved < count) && !had_pending) {
            struct timespec zero = {0, 0};
            while (sigtimedwait(&pipe_mask, NULL, &zero) < 0 && errno == EINTR) {}
        }
        pthread_sigmask(SIG_SETMASK, &previous_mask, NULL);
    }
    errno = error;
    return moved;
}
#endif

// Whether the system said that it cannot send this file on this socket by itself: the bytes then go through
// tz_net_file_read_at and send, with the same result.
static int tz_net_file_send_unsupported(int error) {
#if defined(_WIN32)
    return error == WSAEINVAL || error == WSAEOPNOTSUPP || error == ERROR_NOT_SUPPORTED || error == ERROR_INVALID_FUNCTION;
#else
    return error == EINVAL || error == ENOSYS || error == EOPNOTSUPP || error == ENOTSUP;
#endif
}

// One step of the system's own file send (Linux and macOS sendfile, Windows TransmitFile) of up to `want` bytes
// from `position`: the error number or 0, and in `*moved` what was sent (macOS sends a part and then reports
// EAGAIN). No error and nothing sent is the end of the file. TZ_NET_E_CLOSED when the stream was closed before
// the step: the socket is pinned for the system call that takes its descriptor, and no longer (the count ends
// before TZ_BLOCKING_EXIT, which waits for a P: a close of the stream does not wait for that too, G82).
static int tz_net_file_send_step(struct tz_net_file_send *send, int64_t position, int64_t want, int64_t *moved) {
    *moved = 0;
#if defined(_WIN32)
    OVERLAPPED at;
    memset(&at, 0, sizeof at);
    at.Offset = (DWORD)((uint64_t)position & UINT64_C(0xffffffff));
    at.OffsetHigh = (DWORD)((uint64_t)position >> 32);
    at.hEvent = send->done;
    // The file may have been cut since the call began: a request past its end fails, and one for 0 bytes sends
    // to the end, so each request stays inside the file as it is now.
    LARGE_INTEGER size;
    if (!GetFileSizeEx(send->file, &size)) return (int)GetLastError();
    if (position >= size.QuadPart) return 0;
    if (want > size.QuadPart - position) want = size.QuadPart - position;
    if (!ResetEvent(send->done)) return (int)GetLastError();
    // The request is the socket's own once TransmitFile has taken it, whatever happens to the socket's number
    // afterwards, so the pin is for that call alone: a close during the wait below ends the request as before.
    struct tz_net_socket pinned;
    if (!tz_net_pin(send->handle, 0, &pinned)) return TZ_NET_E_CLOSED;
    // The call ends when the bytes are with the system, whatever the socket's non-blocking mode says, so a
    // tzroutine lets its P go for it (TZ08) and the deadline cancels it.
    TZ_BLOCKING_ENTER();
    int error = send->transmit(pinned.descriptor, send->file, (DWORD)want, 0, &at, NULL, 0) ? 0 : WSAGetLastError();
    tz_net_unpin(&pinned);
    TZ_BLOCKING_EXIT();
    int expired = 0;
    if (error == WSA_IO_PENDING) {
        error = 0;
        DWORD milliseconds = INFINITE;
        if (send->timer.timeout_ms >= 0) {
            int64_t remaining = send->timer.timeout_ms == 0 ? 0 : tz_net_timer_remaining(&send->timer);
            int64_t rounded = remaining <= 0 ? 0 : remaining > INT64_MAX - 999999 ? INT_MAX : (remaining + 999999) / 1000000;
            milliseconds = rounded > INT_MAX ? (DWORD)INT_MAX : (DWORD)rounded;
        }
        TZ_BLOCKING_ENTER();
        if (WaitForSingleObject(send->done, milliseconds) != WAIT_OBJECT_0) {
            // The request must be over before `at` goes away: cancelled, or finished after all. The system
            // aborts the connection of a send that it cancels (a later send reports WSAECONNABORTED): what
            // went out is unknown, and the stream is one to close on every host after a timeout.
            expired = 1;
            CancelIoEx((HANDLE)send->descriptor, &at);
            WaitForSingleObject(send->done, INFINITE);
        }
        TZ_BLOCKING_EXIT();
    }
    if (error != 0) return error;
    DWORD transferred = 0, flags = 0;
    if (!WSAGetOverlappedResult(send->descriptor, &at, &transferred, FALSE, &flags)) {
        error = WSAGetLastError();
        if (expired && error == WSA_OPERATION_ABORTED) error = send->timer.timeout_ms == 0 ? TZ_NET_E_PENDING : TZ_NET_E_TIMEDOUT;
        return error;
    }
    *moved = (int64_t)transferred;
    return 0;
#elif defined(__APPLE__)
    off_t length = (off_t)want;
    struct tz_net_socket pinned;
    if (!tz_net_pin(send->handle, 0, &pinned)) return TZ_NET_E_CLOSED;
    TZ_BLOCKING_ENTER();
    int failed = sendfile(send->file, pinned.descriptor, (off_t)position, &length, NULL, 0);
    int error = failed != 0 ? errno : 0;
    tz_net_unpin(&pinned);
    TZ_BLOCKING_EXIT();
    *moved = (int64_t)length;
    // A socket that is full is reported before the end of the file is, and at the end there is nothing to wait for.
    if (error == EAGAIN && length == 0) {
        struct stat information;
        if (fstat(send->file, &information) == 0 && S_ISREG(information.st_mode) && position >= (int64_t)information.st_size) error = 0;
    }
    return error;
#elif defined(__linux__)
    off_t from = (off_t)position;
    struct tz_net_socket pinned;
    if (!tz_net_pin(send->handle, 0, &pinned)) return TZ_NET_E_CLOSED;
    TZ_BLOCKING_ENTER();
    ssize_t count = tz_net_sendfile_quiet(pinned.descriptor, send->file, &from, (size_t)want);
    int error = count < 0 ? errno : 0;
    tz_net_unpin(&pinned);
    TZ_BLOCKING_EXIT();
    if (count > 0) *moved = (int64_t)count;
    // An offset at or past the largest file that the file system can hold (16 TiB on ext4) is past the end of this one.
    return error == EOVERFLOW ? 0 : error;
#else
    (void)send;
    (void)position;
    (void)want;
    return ENOSYS;
#endif
}

// Sends up to `count` bytes of the file from `offset`: the bytes sent, which are fewer only when the file ends
// first, or the negated status. The system moves the bytes from its file cache to the socket while it can; a file
// that it cannot send that way goes through a buffer on the stack instead (`kernel` 0). A socket that is full is
// waited for like a write, on a tzroutine in the netpoller.
static int64_t tz_net_file_send(struct tz_net_file_send *send, int kernel, int64_t offset, int64_t count) {
    unsigned char buffer[TZ_NET_SEND_FILE_BUFFER];
    size_t held = 0, held_at = 0; // the bytes of `buffer` that are read and not sent yet
    int64_t sent = 0;
    while (sent < count) {
        int64_t moved = 0;
        int error = 0;
        int end = 0;
        if (kernel) {
            int64_t want = count - sent < TZ_NET_MAX_SEND ? count - sent : TZ_NET_MAX_SEND;
            error = tz_net_file_send_step(send, offset + sent, want, &moved);
            // A stream has its handle because it is connected, so "not connected" (macOS, part way) is a peer
            // that is gone: what a send reports as a broken pipe.
            if (error == TZ_NET_E_NOTCONN) error = TZ_NET_E_PIPE;
            if (moved == 0 && tz_net_file_send_unsupported(error)) {
                kernel = 0;
                continue;
            }
            end = error == 0 && moved == 0;
        } else {
            if (held == 0) {
                size_t room = count - sent < (int64_t)sizeof buffer ? (size_t)(count - sent) : sizeof buffer;
                held_at = 0;
                error = tz_net_file_read_at(send->file, buffer, room, offset + sent, &held);
                end = error == 0 && held == 0;
            }
            if (held > 0) {
                // The read can take long. A stream that another tzroutine closed meanwhile does not get the bytes,
                // and neither does the socket that has the number of its descriptor by now: the pin finds the
                // handle closed.
                struct tz_net_socket pinned;
                if (!tz_net_pin(send->handle, 0, &pinned)) return -tz_net_error(TZ_NET_E_CLOSED);
                int64_t accepted = tz_net_send_stream(pinned.descriptor, buffer + held_at, held);
                tz_net_unpin(&pinned);
                if (accepted > 0) {
                    moved = accepted;
                    held_at += (size_t)accepted;
                    held -= (size_t)accepted;
                } else {
                    error = accepted < 0 ? tz_net_errno() : TZ_NET_E_WOULDBLOCK;
                }
            }
        }
        sent += moved;
        if (end || sent >= count) break;
        if (error == 0 || error == TZ_NET_E_INTR) {
            if (send->timer.timeout_ms > 0 && tz_net_timer_remaining(&send->timer) <= 0) {
                return -tz_net_error(TZ_NET_E_TIMEDOUT);
            }
            continue;
        }
        if (TZ_NET_WOULD_BLOCK(error)) error = tz_net_wait_ctx(send->descriptor, TZ_NET_POLL_WRITE, &send->timer, send->handle, NULL);
        if (error != 0) {
            // A close of the socket by another tzroutine ends the call like a read: it reports the closed handle.
            if (!tz_net_still_open(send->handle, (intptr_t)send->descriptor)) error = TZ_NET_E_CLOSED;
            return -tz_net_error(error);
        }
    }
    return sent;
}

// Sends `count` bytes of an open file from `offset` on a stream (`operation` 0: TCP, 1: Unix) within `timeout`
// milliseconds (-1: no limit) for the whole call: the bytes sent or the negated status. `file` is what
// tsuzuri_os_file_acquire (os.c) said of the File.Handle: a descriptor (Windows: a file object) that is this
// call's own until the caller gives it to tsuzuri_os_file_release, so nothing that another thread closes or opens
// meanwhile changes what is sent; or the negated status of a handle that is closed or not readable. This file
// neither opens nor closes it. The file is read at `offset`, and no position is read or moved (on Windows the
// file object is not the File.Handle's), so several calls can send parts of one handle at once.
TZ_NET_API int64_t tsuzuri_net_send_file(int32_t operation, int64_t handle, int64_t file, int64_t offset, int64_t count, int64_t timeout) {
    if ((operation != 0 && operation != 1) || offset < 0 || count < 0) return -tz_net_invalid_input();
    struct tz_net_socket socket_entry;
    if (!tz_net_find(handle, operation == 0 ? TZ_NET_STREAM : TZ_NET_UNIX_STREAM, &socket_entry)) return -tz_net_bad_handle();
    if (file < 0) return file;
    if (count == 0) return 0;
    if (count > INT64_MAX - offset) count = INT64_MAX - offset;
    struct tz_net_file_send send;
    send.descriptor = socket_entry.descriptor;
    send.handle = handle;
    send.timer.timeout_ms = timeout;
    send.timer.deadline = -1;
#if defined(_WIN32)
    send.file = (HANDLE)(intptr_t)file;
    // TransmitFile sends to the end of the file when it is asked for 0 bytes and fails past it, so the count
    // stays inside the file.
    LARGE_INTEGER size;
    int64_t result = 0;
    int ready = 0;
    if (!GetFileSizeEx(send.file, &size)) {
        result = -tz_net_error((int)GetLastError());
    } else if (offset < size.QuadPart) {
        if (count > size.QuadPart - offset) count = size.QuadPart - offset;
        send.done = CreateEventW(NULL, TRUE, FALSE, NULL);
        if (send.done == NULL) {
            result = -tz_net_error((int)GetLastError());
        } else {
            ready = 1;
        }
    }
    if (ready) {
        GUID extension = {0xb5367df0, 0xcbac, 0x11cf, {0x95, 0xca, 0x00, 0x80, 0x5f, 0x48, 0xa1, 0x92}}; // WSAID_TRANSMITFILE
        DWORD returned = 0;
        send.transmit = NULL;
        // A Unix socket goes through the buffer: nothing says that its provider takes TransmitFile.
        int kernel = 0;
        if (operation == 0 && tz_net_pin(handle, 0, &socket_entry)) {
            kernel = WSAIoctl(socket_entry.descriptor, SIO_GET_EXTENSION_FUNCTION_POINTER, &extension, (DWORD)sizeof extension,
                              &send.transmit, (DWORD)sizeof send.transmit, &returned, NULL, NULL) == 0
                && send.transmit != NULL;
            tz_net_unpin(&socket_entry);
        }
        result = tz_net_file_send(&send, kernel, offset, count);
        CloseHandle(send.done);
    }
    return result;
#else
    send.file = (tz_net_file)file;
    return tz_net_file_send(&send, 1, offset, count);
#endif
}

// Closes a handle: the handle is dead afterwards even when the system reports a failure. Waits on the socket end
// first, and the descriptor closes after that: at once, or, when another thread is inside a system call on it or
// has not left its poll of it yet, when that has ended (G80). Either way it is closed when this returns, with what
// the system said of the close (G82).
static int64_t tz_net_close_handle(int64_t handle) {
    tz_net_fd descriptor;
    struct tz_net_slot *entry = tz_net_forget(handle, &descriptor);
    if (entry == NULL) return tz_net_bad_handle();
    // A call that waits on the socket, in the netpoller (TZ08) or in poll (G83), wakes and reports the closed handle;
    // a wait that starts later finds the handle forgotten above and does not start.
    tz_net_wake_waiters(entry);
    tz_net_notify_close(descriptor);
    int error = tz_net_close_slot(entry, handle);
    return error == 0 || error == TZ_NET_E_INTR ? 0 : tz_net_error(error);
}

// op 0 closes a socket of any kind. op 1..3 shut down a TCP stream (Read, Write, Both);
// op 4..6 shut down a Unix stream (Read, Write, Both).
TZ_NET_API int64_t tsuzuri_net_close(int32_t operation, int64_t handle) {
    if (operation < 0 || operation > 6) return tz_net_invalid_input();
    if (operation == 0) return tz_net_close_handle(handle);
    int expected = operation <= 3 ? TZ_NET_STREAM : TZ_NET_UNIX_STREAM;
    int mode = operation <= 3 ? operation : operation - 3;
    struct tz_net_socket socket_entry;
    if (!tz_net_pin(handle, expected, &socket_entry)) return tz_net_bad_handle();
    int how = mode == 1 ? TZ_NET_SHUTDOWN_READ : mode == 2 ? TZ_NET_SHUTDOWN_WRITE : TZ_NET_SHUTDOWN_BOTH;
    int error = shutdown(socket_entry.descriptor, how) == 0 ? 0 : tz_net_errno();
    tz_net_unpin(&socket_entry);
    return error == 0 ? 0 : tz_net_error(error);
}

// The options of tsuzuri_net_option on the descriptor of a stream that the caller has pinned.
static int64_t tz_net_option_pinned(tz_net_fd descriptor, int32_t operation, int64_t value) {
    if (operation == 0) {
        int flag = 0;
        socklen_t size = (socklen_t)sizeof flag;
        if (getsockopt(descriptor, IPPROTO_TCP, TCP_NODELAY, (char *)&flag, &size) != 0) {
            return -tz_net_error(tz_net_errno());
        }
        return flag != 0 ? 1 : 0;
    }
    if (operation == 1) {
        int flag = value != 0 ? 1 : 0;
        if (setsockopt(descriptor, IPPROTO_TCP, TCP_NODELAY, (const char *)&flag, (socklen_t)sizeof flag) != 0) {
            return -tz_net_error(tz_net_errno());
        }
        return 0;
    }
#if defined(_WIN32)
    int flag = value > 0 ? 1 : 0;
    if (setsockopt(descriptor, SOL_SOCKET, SO_KEEPALIVE, (const char *)&flag, (int)sizeof flag) != 0) {
        return -tz_net_error(tz_net_errno());
    }
    if (value > 0) {
        struct tz_net_tcp_keepalive keepalive;
        keepalive.onoff = 1;
        keepalive.keepalivetime = (u_long)value;
        keepalive.keepaliveinterval = 1000;
        DWORD returned = 0;
        if (WSAIoctl(descriptor, SIO_KEEPALIVE_VALS, &keepalive, (DWORD)sizeof keepalive,
                     NULL, 0, &returned, NULL, NULL) != 0) {
            return -tz_net_error(tz_net_errno());
        }
    }
    return 0;
#else
    int flag = value > 0 ? 1 : 0;
    if (setsockopt(descriptor, SOL_SOCKET, SO_KEEPALIVE, &flag, (socklen_t)sizeof flag) != 0) {
        return -tz_net_error(tz_net_errno());
    }
    if (value > 0) {
        int secs = (int)((value + 999) / 1000);
#if defined(__APPLE__)
        if (secs > 2147483) secs = 2147483;
        if (setsockopt(descriptor, IPPROTO_TCP, TCP_KEEPALIVE, &secs, (socklen_t)sizeof secs) != 0) {
            return -tz_net_error(tz_net_errno());
        }
#elif defined(TCP_KEEPIDLE)
        if (secs > 32767) secs = 32767;
        if (setsockopt(descriptor, IPPROTO_TCP, TCP_KEEPIDLE, &secs, (socklen_t)sizeof secs) != 0) {
            return -tz_net_error(tz_net_errno());
        }
#endif
    }
    return 0;
#endif
}

// op 0 gets TCP_NODELAY on a stream (0 or 1); op 1 sets TCP_NODELAY (`value` 0 or 1, returns 0);
// op 2 sets TCP keep-alive (`value == -1` disables SO_KEEPALIVE; `1 <= value <= INT_MAX` enables
// SO_KEEPALIVE with idle time `value` milliseconds, returns 0).
// Returns the negated status (< 0) on failure (E22, E25).
TZ_NET_API int64_t tsuzuri_net_option(int32_t operation, int64_t handle, int64_t value) {
    if (operation < 0 || operation > 2) return -tz_net_invalid_input();
    if (operation == 1 && value != 0 && value != 1) return -tz_net_invalid_input();
    if (operation == 2 && value != -1 && (value < 1 || value > INT_MAX)) return -tz_net_invalid_input();
    struct tz_net_socket socket_entry;
    if (!tz_net_pin(handle, TZ_NET_STREAM, &socket_entry)) return -tz_net_bad_handle();
    int64_t result = tz_net_option_pinned(socket_entry.descriptor, operation, value);
    tz_net_unpin(&socket_entry);
    return result;
}

// ---- Error classes and name resolution ----

// The Net.ErrorKind index of an error number: 0 TimedOut, 1 ConnectionRefused, 2 ConnectionReset, 3 AddressInUse,
// 4 AddressNotAvailable, 5 Unreachable, and 6 for anything else (and for 0, which is no system code).
TZ_NET_API int64_t tsuzuri_net_classify(int32_t code) {
    switch (code) {
    case TZ_NET_E_TIMEDOUT:
        return 0;
    case TZ_NET_E_CONNREFUSED:
        return 1;
    case TZ_NET_E_CONNRESET:
    case TZ_NET_E_CONNABORTED:
    case TZ_NET_E_PIPE:
        return 2;
    case TZ_NET_E_ADDRINUSE:
        return 3;
    case TZ_NET_E_ADDRNOTAVAIL:
        return 4;
    case TZ_NET_E_NETUNREACH:
    case TZ_NET_E_HOSTUNREACH:
    case TZ_NET_E_NETDOWN:
    case TZ_NET_E_HOSTDOWN:
        return 5;
    default:
        return 6;
    }
}

// What getaddrinfo reports, as a status: a name that is not found is NotFound (code 0), a failed system call is its
// errno, and the rest is Other with no code, because the numbers of EAI_ values mean something else as errno.
static int64_t tz_net_resolve_error(int failure) {
    if (failure == EAI_NONAME
#if defined(EAI_NODATA)
        || failure == EAI_NODATA
#endif
    ) {
        return tz_net_status(TZ_NET_NOT_FOUND, 0);
    }
#if defined(EAI_SYSTEM)
    if (failure == EAI_SYSTEM) return tz_net_error(errno);
#endif
    return tz_net_status(TZ_NET_OTHER, 0);
}

// Looks a host up (the system's resolver, which blocks and cannot be interrupted): the 20-byte address records
// with `port`, in the system's order, without repeats, at most 64. The runtime does not decide what an address is:
// `Net.resolve` gives the host text that `Net.parse_ip` can read to that parser alone, and a host that the system
// itself reads as a numeric address ("127.1", "0x7f000001", "fe80::1%en0": each system has its own forms) is
// refused here (InvalidInput), so no text that the strict parser rejects is ever resolved as an address.
TZ_NET_API int64_t tsuzuri_net_resolve(struct tz_net_buffer *output, const unsigned char *host, int64_t length, int64_t port) {
    tz_net_clear(output);
    if (length < 1 || length > 253 || port < 0 || port > 65535 || memchr(host, 0, (size_t)length) != NULL) return tz_net_invalid_input();
    int started = tz_net_start();
    if (started != 0) return tz_net_error(started);
    char name[254];
    memcpy(name, host, (size_t)length);
    name[length] = '\0';
    struct addrinfo hints;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo *list = NULL;
    // AI_NUMERICHOST forbids every name lookup: it only asks whether the system would read the text as an address.
    hints.ai_flags = AI_NUMERICHOST;
    if (getaddrinfo(name, NULL, &hints, &list) == 0) {
        freeaddrinfo(list);
        return tz_net_invalid_input();
    }
    hints.ai_flags = 0;
    list = NULL;
    // The resolver may wait for the network: a tzroutine lets its P go (TZ08), which keeps errno.
    TZ_BLOCKING_ENTER();
    int failure = getaddrinfo(name, NULL, &hints, &list);
    TZ_BLOCKING_EXIT();
    if (failure != 0) return tz_net_resolve_error(failure);
    unsigned char records[TZ_NET_MAX_RESOLVED * TZ_NET_RECORD];
    size_t count = 0;
    for (const struct addrinfo *entry = list; entry != NULL && count < TZ_NET_MAX_RESOLVED; entry = entry->ai_next) {
        if (entry->ai_addr == NULL || (entry->ai_family != AF_INET && entry->ai_family != AF_INET6)) continue;
        unsigned char *record = records + count * TZ_NET_RECORD;
        tz_net_record(record, entry->ai_addr);
        record[2] = (unsigned char)((uint64_t)port >> 8);
        record[3] = (unsigned char)((uint64_t)port & 0xff);
        int repeated = 0;
        for (size_t earlier = 0; earlier < count && !repeated; earlier++) {
            repeated = memcmp(records + earlier * TZ_NET_RECORD, record, TZ_NET_RECORD) == 0;
        }
        if (!repeated) count++;
    }
    freeaddrinfo(list);
    if (count == 0) return tz_net_status(TZ_NET_NOT_FOUND, 0);
    return tz_net_deliver(output, records, count * TZ_NET_RECORD);
}
