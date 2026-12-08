/* The Windows half of the tzroutine runtime (TZ01 Phase 2): the OS calls of src/runtime/tzroutine.c
 * mapped to Win32. A tzroutine is a Fiber (its stack, guard and registers, including the
 * floating-point state with FIBER_FLAG_FLOAT_SWITCH, are the OS's); waiting uses SRW locks and
 * condition variables. Every name starts with tzr_ or TZR_, so that the driver can put this file in
 * the same translation unit as the other parts of the runtime. tzroutine.c declares tzr_fatal before
 * including it. */
#ifndef TZR_WINDOWS_H
#define TZR_WINDOWS_H
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <windows.h>
#include <errno.h>
#include <fenv.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* No weak definitions on COFF. */
#define TZR_API

/* The scheduler's lock and the timer thread's wakeup. */
typedef SRWLOCK tzr_mutex;
typedef CONDITION_VARIABLE tzr_cond;
#define TZR_MUTEX_INIT SRWLOCK_INIT
#define TZR_COND_INIT CONDITION_VARIABLE_INIT
static inline void tzr_mutex_lock(tzr_mutex *m) { AcquireSRWLockExclusive(m); }
static inline void tzr_mutex_unlock(tzr_mutex *m) { ReleaseSRWLockExclusive(m); }
static inline void tzr_cond_signal(tzr_cond *c) { WakeConditionVariable(c); }
/* The timer thread's wakeup needs nothing more: the timeout below is relative. */
static inline void tzr_timer_cond_init(tzr_cond *c) { (void)c; }
/* Waits at most `ns` nanoseconds (rounded up to whole milliseconds and at most one day; the caller
 * looks at the clock again), or until signalled when ns < 0. */
static inline void tzr_cond_wait_for(tzr_cond *c, tzr_mutex *m, int64_t ns) {
    const int64_t day = 86400000;
    int64_t ms = ns < 0 ? day : ns / 1000000 + (ns % 1000000 != 0);
    if (ms > day) ms = day;
    (void)SleepConditionVariableSRW(c, m, (DWORD)ms, 0); /* FALSE with ERROR_TIMEOUT is a timeout */
}

#ifndef CREATE_WAITABLE_TIMER_HIGH_RESOLUTION
#define CREATE_WAITABLE_TIMER_HIGH_RESOLUTION 0x00000002 /* the MinGW and SDK headers guard it differently */
#endif
/* A high-resolution waitable timer (W34) and, for a wait that others end early, an auto-reset event
 * (W41). Only the waiting thread touches `timer`; `wake` is made before the thread starts and lives
 * as long as the process, so any thread may set it. */
#define TZR_HAS_SYSMON_HIRES 1
#define TZR_HAS_HIRES 1
typedef struct {
    HANDLE timer;      /* NULL: the condition variable's millisecond wait */
    HANDLE wake;       /* NULL: nobody ends the wait early (sysmon) */
    _Atomic int hires; /* 1 while `timer` is in use: tests and benchmarks read it */
} tzr_hires;

#ifndef TZR_HIRES_CREATE_TIMER
#define TZR_HIRES_CREATE_TIMER() \
    CreateWaitableTimerExW(NULL, NULL, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_MODIFY_STATE | SYNCHRONIZE)
#endif
#ifndef TZR_HIRES_CREATE_EVENT
#define TZR_HIRES_CREATE_EVENT() CreateEventW(NULL, FALSE, FALSE, NULL)
#endif
#ifndef TZR_HIRES_SET_TIMER
#define TZR_HIRES_SET_TIMER(timer, due) SetWaitableTimerEx((timer), (due), 0, NULL, NULL, NULL, 0)
#endif
#ifndef TZR_HIRES_WAIT_SINGLE
#define TZR_HIRES_WAIT_SINGLE(handle) WaitForSingleObject((handle), INFINITE)
#endif
#ifndef TZR_HIRES_WAIT_MULTIPLE
#define TZR_HIRES_WAIT_MULTIPLE(count, handles) WaitForMultipleObjects((count), (handles), FALSE, INFINITE)
#endif
#ifndef TZR_HIRES_CLOSE_HANDLE
#define TZR_HIRES_CLOSE_HANDLE(handle) CloseHandle(handle)
#endif
#ifndef TZR_HIRES_COND_WAIT
#define TZR_HIRES_COND_WAIT(c, m, ns) tzr_cond_wait_for((c), (m), (ns))
#endif

static void tzr_hires_init(tzr_hires *h, int wakeable) {
    HANDLE timer = TZR_HIRES_CREATE_TIMER();
    if (timer == NULL) {
        h->timer = NULL;
        h->wake = NULL;
        atomic_store_explicit(&h->hires, 0, memory_order_relaxed);
        return;
    }
    HANDLE wake = NULL;
    if (wakeable) {
        wake = TZR_HIRES_CREATE_EVENT();
        if (wake == NULL) {
            TZR_HIRES_CLOSE_HANDLE(timer);
            h->timer = NULL;
            h->wake = NULL;
            atomic_store_explicit(&h->hires, 0, memory_order_relaxed);
            return;
        }
    }
    h->timer = timer;
    h->wake = wake;
    atomic_store_explicit(&h->hires, 1, memory_order_relaxed);
}

/* Waits at most `ns` (>= 0) nanoseconds, or with `ns < 0` until woken (only with `wake`), and returns
 * with `m` held. After a failure with `m` released it returns at once: the caller looks again. */
static void tzr_hires_wait(tzr_hires *h, tzr_cond *c, tzr_mutex *m, int64_t ns) {
    if (h->timer != NULL && (ns >= 0 || h->wake != NULL)) {
        if (ns < 0) {
            tzr_mutex_unlock(m);
            DWORD result = TZR_HIRES_WAIT_SINGLE(h->wake);
            tzr_mutex_lock(m);
            if (result == WAIT_OBJECT_0) return;
            TZR_HIRES_CLOSE_HANDLE(h->timer);
            h->timer = NULL;
            atomic_store_explicit(&h->hires, 0, memory_order_relaxed);
            return;
        }
        const int64_t day = 86400 * (int64_t)1000000000;
        LARGE_INTEGER due;
        due.QuadPart = -(((ns < day ? ns : day) + 99) / 100); /* relative, in 100 ns units, rounded up */
        if (due.QuadPart == 0) due.QuadPart = -1;
        if (TZR_HIRES_SET_TIMER(h->timer, &due)) {
            tzr_mutex_unlock(m);
            DWORD result;
            if (h->wake != NULL) {
                HANDLE handles[2] = { h->timer, h->wake };
                result = TZR_HIRES_WAIT_MULTIPLE(2, handles);
            } else {
                result = TZR_HIRES_WAIT_SINGLE(h->timer);
            }
            tzr_mutex_lock(m);
            if (result == WAIT_OBJECT_0 || (h->wake != NULL && result == WAIT_OBJECT_0 + 1)) return;
            TZR_HIRES_CLOSE_HANDLE(h->timer);
            h->timer = NULL;
            atomic_store_explicit(&h->hires, 0, memory_order_relaxed);
            return;
        }
        TZR_HIRES_CLOSE_HANDLE(h->timer); /* `m` was never released: fall back to the condition variable now */
        h->timer = NULL;
        atomic_store_explicit(&h->hires, 0, memory_order_relaxed);
    }
    TZR_HIRES_COND_WAIT(c, m, ns);
}

static inline void tzr_hires_wake(tzr_hires *h) {
    if (h->wake != NULL) (void)SetEvent(h->wake);
}
static inline void tzr_hires_clear_wake(tzr_hires *h) {
    if (h->wake != NULL) (void)ResetEvent(h->wake);
}

/* sysmon's periodic wait (W34, W29): `wake` ends a round early when a callback waits for a P. */
static tzr_hires tzr_sysmon_wait_state;
#define tzr_sysmon_hires (tzr_sysmon_wait_state.hires)
static void tzr_sysmon_wait_init(void) {
    tzr_hires_init(&tzr_sysmon_wait_state, 1);
}
static void tzr_sysmon_wait(tzr_cond *c, tzr_mutex *m, int64_t ns) {
    tzr_hires_wait(&tzr_sysmon_wait_state, c, m, ns);
}

typedef INIT_ONCE tzr_once;
#define TZR_ONCE_INIT INIT_ONCE_STATIC_INIT
static BOOL CALLBACK tzr_once_call(PINIT_ONCE once, PVOID parameter, PVOID *context) {
    (void)once;
    (void)context;
    void (**initialize)(void) = parameter;
    (*initialize)();
    return TRUE;
}
static inline void tzr_run_once(tzr_once *once, void (*initialize)(void)) {
    if (!InitOnceExecuteOnce(once, tzr_once_call, &initialize, NULL)) tzr_fatal("InitOnceExecuteOnce failed");
}

static inline void tzr_os_yield(void) { (void)SwitchToThread(); }
static inline long tzr_online_cpus(void) { return (long)GetActiveProcessorCount(ALL_PROCESSOR_GROUPS); }
static inline size_t tzr_page_size(void) {
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    return (size_t)info.dwPageSize;
}

/* W07: non-continuable fail-fast with STATUS_ILLEGAL_INSTRUCTION (0xC000001D), so SEH frames
 * above a callback or scheduler wait cannot swallow a runtime trap. */
#ifndef FAIL_FAST_GENERATE_EXCEPTION_ADDRESS
#define FAIL_FAST_GENERATE_EXCEPTION_ADDRESS 0x1
#endif
#ifndef FAIL_FAST_NO_HARD_ERROR_DLG
#define FAIL_FAST_NO_HARD_ERROR_DLG 0x2
#endif
static __declspec(noreturn) void tzr_fail_fast(void) {
    EXCEPTION_RECORD record;
    ZeroMemory(&record, sizeof record);
    record.ExceptionCode = (DWORD)0xC000001Du;
    record.ExceptionFlags = EXCEPTION_NONCONTINUABLE;
    record.NumberParameters = 1;
    record.ExceptionInformation[0] = 0;
    RaiseFailFastException(&record, NULL, FAIL_FAST_GENERATE_EXCEPTION_ADDRESS | FAIL_FAST_NO_HARD_ERROR_DLG);
    __builtin_unreachable();
}
#define TZR_TRAP() tzr_fail_fast()

/* W04: sends UTF-8 runtime reports directly to STD_ERROR_HANDLE via WriteFile, or to
 * OutputDebugStringW in <=255-byte UTF-8 chunks when stderr is absent or cannot be written. */
static void tzr_debugger_write(const char *data, size_t length) {
    WCHAR wide[256];
    size_t offset = 0;
    while (offset < length) {
        size_t remaining = length - offset;
        size_t take = remaining;
        if (take > 255) {
            take = 255;
            while (take > 0 && (((unsigned char)data[offset + take] & 0xc0u) == 0x80u)) {
                take--;
            }
            if (take == 0) take = 255;
        }
        int count = MultiByteToWideChar(CP_UTF8, 0, data + offset, (int)take, wide, 255);
        wide[count > 0 ? count : 0] = 0;
        OutputDebugStringW(wide);
        offset += take;
    }
}

static void tzr_report(const char *text, size_t length) {
    HANDLE handle = GetStdHandle(STD_ERROR_HANDLE);
    if (handle == NULL || handle == INVALID_HANDLE_VALUE) {
        tzr_debugger_write(text, length);
        return;
    }
    size_t offset = 0;
    while (offset < length) {
        size_t remaining = length - offset;
        DWORD chunk = remaining > (1u << 30) ? (DWORD)(1u << 30) : (DWORD)remaining;
        DWORD written = 0;
        if (!WriteFile(handle, text + offset, chunk, &written, NULL) || written == 0) {
            tzr_debugger_write(text, length);
            return;
        }
        offset += written;
    }
}

/* tzr_lock: an SRW lock (8 bytes, all-zero is unlocked). R1 makes the thread that locked it the one
 * that unlocks it, which SRW locks require. */
typedef struct { SRWLOCK lock; } tzr_lock;
_Static_assert(sizeof(tzr_lock) == 8, "a tzr_lock is 8 bytes");
static void tzr_lock_acquire(tzr_lock *l) { AcquireSRWLockExclusive(&l->lock); }
static void tzr_lock_release(tzr_lock *l) { ReleaseSRWLockExclusive(&l->lock); }

/* tzr_note: a one-shot wakeup for an OS thread (an idle M, a parked pseudo-G). */
typedef struct {
    SRWLOCK lock;
    CONDITION_VARIABLE cond;
    int set;
} tzr_note;

static void tzr_note_init(tzr_note *n) {
    InitializeSRWLock(&n->lock);
    InitializeConditionVariable(&n->cond);
    n->set = 0;
}
static void tzr_note_wake(tzr_note *n) {
    AcquireSRWLockExclusive(&n->lock);
    n->set = 1;
    WakeConditionVariable(&n->cond);
    ReleaseSRWLockExclusive(&n->lock);
}
static void tzr_note_sleep(tzr_note *n) {
    AcquireSRWLockExclusive(&n->lock);
    while (!n->set) {
        if (!SleepConditionVariableSRW(&n->cond, &n->lock, INFINITE, 0)) tzr_fatal("SleepConditionVariableSRW failed");
    }
    n->set = 0;
    ReleaseSRWLockExclusive(&n->lock);
}
static inline void tzr_note_destroy(tzr_note *n) { (void)n; }

static int64_t tzr_nanotime(void) {
    LARGE_INTEGER frequency, counter;
    QueryPerformanceFrequency(&frequency);
    QueryPerformanceCounter(&counter);
    /* Whole seconds and the rest apart, so that the product stays far below 2^63 (net.c does the same). */
    int64_t seconds = counter.QuadPart / frequency.QuadPart;
    int64_t rest = counter.QuadPart % frequency.QuadPart;
    return seconds * 1000000000 + rest * 1000000000 / frequency.QuadPart;
}

/* Starts a detached thread whose stack reserves `stack` bytes (0: the executable's default). */
typedef struct {
    void *(*run)(void *);
    void *arg;
} tzr_thread_args;
static DWORD WINAPI tzr_thread_entry(LPVOID pointer) {
    tzr_thread_args args = *(tzr_thread_args *)pointer;
    free(pointer);
    args.run(args.arg);
    return 0;
}
static void tzr_thread_start(void *(*run)(void *), void *arg, size_t stack, const char *failure) {
    tzr_thread_args *args = malloc(sizeof *args);
    if (args == NULL) tzr_fatal(failure);
    args->run = run;
    args->arg = arg;
    HANDLE thread = CreateThread(NULL, stack, tzr_thread_entry, args, stack ? STACK_SIZE_PARAM_IS_A_RESERVATION : 0, NULL);
    if (thread == NULL) tzr_fatal(failure);
    CloseHandle(thread);
}

/* g0 -> G and G -> g0. The fiber saves its own registers; sp is unused. FIBER_FLAG_FLOAT_SWITCH
 * switches the control words (MXCSR, the x87 control word), not the x87 status word, so on x64
 * each context keeps its x87 environment (its exception flags) here, as tzr_switch does elsewhere. */
static inline void tzr_fiber_switch(void *fiber) {
#if defined(_M_X64) || defined(__x86_64__)
    struct { unsigned char bytes[28]; } x87;
    __asm__ volatile("fnstenv %0" : "=m"(x87));
    SwitchToFiber(fiber);
    __asm__ volatile("fldenv %0" : : "m"(x87));
#else
    SwitchToFiber(fiber);
#endif
}
#define TZR_TO_G(m, g) ((void)(m), tzr_fiber_switch((g)->fiber))
#define TZR_TO_G0(m, g) ((void)(g), tzr_fiber_switch((m)->g0_fiber))

/* A G's fiber: `reserve` bytes of address space, committed as the stack grows. A commit as large
 * as the reserve would make the OS round the reserve up to 1 MiB, so it stays below it; a 64 KiB
 * small-class fiber starts with 8 KiB (two 4 KiB pages) committed so idle routines stay compact. */
static void *tzr_fiber_create(size_t reserve, LPFIBER_START_ROUTINE start, void *g) {
    size_t commit = reserve <= 64 * 1024 ? 8 * 1024 : (reserve / 4 < 64 * 1024 ? reserve / 4 : 64 * 1024);
    return CreateFiberEx(commit, reserve, FIBER_FLAG_FLOAT_SWITCH, start, g);
}

/* TZ16: the OS delivers a stack overflow on the stack that overflowed, in what its guard region
 * holds: the exception's CONTEXT with the processor's extended state, and the frames of the
 * dispatch. Where that state includes AMX (XState features 0x608e7: some VMs of Windows Server 2022
 * on a Xeon Platinum 8573C or a Xeon 6973P-C) the CONTEXT takes 11,567 bytes instead of 3,247, the
 * default guard region of a fiber no longer holds it, and the overflow of a tzroutine ended the
 * process with STATUS_ACCESS_VIOLATION instead of STATUS_STACK_OVERFLOW, whatever the size of the
 * stack. So on a machine whose CONTEXT is larger than a page, every G's fiber guarantees the CONTEXT
 * and one page more, in whole pages, for its overflow (16 KiB there; 12 KiB was the smallest
 * guarantee that worked, 8 KiB did not). The other machines keep the OS's default (a guarantee of
 * 0), and with it the usable part of their stacks. */
#ifndef CONTEXT_XSTATE
#define CONTEXT_XSTATE (CONTEXT_AMD64 | 0x00000040L)
#endif
static ULONG tzr_fiber_guarantee; /* written once by tzr_init, before the first fiber */
static inline ULONG tzr_guarantee_for_context(DWORD context_bytes) {
    if (context_bytes <= 4096) return 0;
    return (ULONG)((context_bytes + 4096 + 4095) / 4096 * 4096);
}
static void tzr_fiber_guarantee_init(void) {
#if defined(_M_X64) || defined(__x86_64__)
    DWORD context_bytes = 0;
    (void)InitializeContext(NULL, CONTEXT_ALL | CONTEXT_XSTATE, NULL, &context_bytes); /* fails with the size it needs */
    tzr_fiber_guarantee = tzr_guarantee_for_context(context_bytes);
#endif
}
/* On the fiber, once, before its first tzroutine. A stack too small for the guarantee keeps the default. */
static inline void tzr_fiber_guarantee_set(void) {
    ULONG guarantee = tzr_fiber_guarantee;
    if (guarantee != 0) (void)SetThreadStackGuarantee(&guarantee);
}

/* Reservation for a tiered stack class (PM13): `usable` bytes plus 16 KiB OS guard headroom and
 * `tzr_fiber_guarantee` (TZ16 AMX XState), rounded up to Windows's 64 KiB allocation granularity. */
static inline size_t tzr_win_stack_reserve(size_t usable) {
    const size_t gran = 64 * 1024;
    size_t total = usable + 16 * 1024 + (size_t)tzr_fiber_guarantee;
    return (total + gran - 1) / gran * gran;
}

/* W28: ensures a 64 KiB stack guarantee on a fiber pinned with `Routine.with_locked_thread` (when
 * its reservation is at least 256 KiB) so W07's first-chance VEH has room to report a stack overflow
 * even inside deep Win32 / shell frames. Unlocked fibers keep the guarantee above (0 on most machines). */
static inline void tzr_lock_stack_guarantee(size_t reserve) {
    if (reserve < 256 * 1024) return;
    ULONG guarantee = 0;
    if (SetThreadStackGuarantee(&guarantee) && guarantee >= 64 * 1024) return;
    guarantee = 64 * 1024;
    (void)SetThreadStackGuarantee(&guarantee);
}

#if defined(TZ_NET_WINSOCK)
/* PR21 Phase 1: Win32/NT IOCP + AFD poll primitives for the Windows netpoller. Self-contained types
 * avoid <winternl.h> / <mswsock.h> divergence between the Windows SDK and MinGW-w64 (zig cc), and
 * ntdll.dll is resolved dynamically so no extra import library is required. */
typedef LONG tzr_ntstatus;
#define TZR_STATUS_SUCCESS             ((tzr_ntstatus)0x00000000L)
#define TZR_STATUS_PENDING             ((tzr_ntstatus)0x00000103L)
#define TZR_STATUS_CANCELLED           ((tzr_ntstatus)0xC0000120L)
#define TZR_NT_SUCCESS(s)              ((tzr_ntstatus)(s) >= 0)

#define TZR_OBJ_CASE_INSENSITIVE       0x00000040UL
#define TZR_FILE_OPEN                  0x00000001UL
#define TZR_IOCTL_AFD_POLL             0x00012024UL

#define TZR_AFD_POLL_RECEIVE           0x0001UL
#define TZR_AFD_POLL_RECEIVE_EXPEDITED 0x0002UL
#define TZR_AFD_POLL_SEND              0x0004UL
#define TZR_AFD_POLL_DISCONNECT        0x0008UL
#define TZR_AFD_POLL_ABORT             0x0010UL
#define TZR_AFD_POLL_LOCAL_CLOSE       0x0020UL
#define TZR_AFD_POLL_CONNECT           0x0040UL
#define TZR_AFD_POLL_ACCEPT            0x0080UL
#define TZR_AFD_POLL_CONNECT_FAIL      0x0100UL

#define TZR_SIO_BSP_HANDLE             0x4800001BUL
#define TZR_SIO_BSP_HANDLE_POLL        0x4800001DUL
#define TZR_SIO_BASE_HANDLE            0x48000022UL

#ifndef FILE_SKIP_SET_EVENT_ON_HANDLE
#define FILE_SKIP_SET_EVENT_ON_HANDLE  0x02
#endif

typedef struct {
    USHORT Length;
    USHORT MaximumLength;
    PWSTR Buffer;
} tzr_unicode_string;

typedef struct {
    ULONG Length;
    HANDLE RootDirectory;
    tzr_unicode_string *ObjectName;
    ULONG Attributes;
    PVOID SecurityDescriptor;
    PVOID SecurityQualityOfService;
} tzr_object_attributes;

typedef struct {
    union {
        tzr_ntstatus Status;
        PVOID Pointer;
    };
    ULONG_PTR Information;
} tzr_io_status_block;

typedef struct {
    HANDLE Handle;
    ULONG Events;
    tzr_ntstatus Status;
} tzr_afd_poll_handle_info;

typedef struct {
    LARGE_INTEGER Timeout;
    ULONG NumberOfHandles;
    ULONG Exclusive;
    tzr_afd_poll_handle_info Handles[1];
} tzr_afd_poll_info;

_Static_assert(sizeof(tzr_unicode_string) == 16, "tzr_unicode_string ABI size");
_Static_assert(sizeof(tzr_object_attributes) == 48, "tzr_object_attributes ABI size");
_Static_assert(sizeof(tzr_io_status_block) == 16, "tzr_io_status_block ABI size");
_Static_assert(sizeof(tzr_afd_poll_handle_info) == 16, "tzr_afd_poll_handle_info ABI size");
_Static_assert(sizeof(tzr_afd_poll_info) == 32, "tzr_afd_poll_info ABI size");

typedef tzr_ntstatus (NTAPI *tzr_nt_create_file_fn)(
    HANDLE *, ACCESS_MASK, tzr_object_attributes *, tzr_io_status_block *,
    LARGE_INTEGER *, ULONG, ULONG, ULONG, ULONG, PVOID, ULONG);
typedef tzr_ntstatus (NTAPI *tzr_nt_device_io_control_file_fn)(
    HANDLE, HANDLE, PVOID, PVOID, tzr_io_status_block *, ULONG, PVOID, ULONG, PVOID, ULONG);
typedef tzr_ntstatus (NTAPI *tzr_nt_cancel_io_file_ex_fn)(
    HANDLE, tzr_io_status_block *, tzr_io_status_block *);

typedef struct {
    tzr_nt_create_file_fn create_file;
    tzr_nt_device_io_control_file_fn device_io_control;
    tzr_nt_cancel_io_file_ex_fn cancel_io_ex;
} tzr_nt_afd_api;

static int tzr_nt_afd_load(tzr_nt_afd_api *api) {
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    if (ntdll == NULL) return 0;
    api->create_file = (tzr_nt_create_file_fn)(void *)GetProcAddress(ntdll, "NtCreateFile");
    api->device_io_control = (tzr_nt_device_io_control_file_fn)(void *)GetProcAddress(ntdll, "NtDeviceIoControlFile");
    api->cancel_io_ex = (tzr_nt_cancel_io_file_ex_fn)(void *)GetProcAddress(ntdll, "NtCancelIoFileEx");
    return api->create_file != NULL && api->device_io_control != NULL && api->cancel_io_ex != NULL;
}

static HANDLE tzr_win_afd_open(const tzr_nt_afd_api *api) {
    static WCHAR device_path[] = L"\\Device\\Afd\\Tsuzuri";
    tzr_unicode_string name;
    name.Length = (USHORT)(sizeof(device_path) - sizeof(WCHAR));
    name.MaximumLength = (USHORT)sizeof(device_path);
    name.Buffer = device_path;
    tzr_object_attributes attr;
    ZeroMemory(&attr, sizeof attr);
    attr.Length = sizeof attr;
    attr.ObjectName = &name;
    attr.Attributes = TZR_OBJ_CASE_INSENSITIVE;
    tzr_io_status_block iosb;
    ZeroMemory(&iosb, sizeof iosb);
    HANDLE handle = NULL;
    tzr_ntstatus st = api->create_file(
        &handle,
        SYNCHRONIZE,
        &attr,
        &iosb,
        NULL,
        0,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        TZR_FILE_OPEN,
        0,
        NULL,
        0);
    if (!TZR_NT_SUCCESS(st) || handle == NULL || handle == INVALID_HANDLE_VALUE) return NULL;
    (void)SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
    (void)SetFileCompletionNotificationModes(handle, FILE_SKIP_SET_EVENT_ON_HANDLE);
    return handle;
}

/* Resolves the underlying AFD base socket handle (unwrapping any Winsock LSP layer). */
static HANDLE tzr_win_base_socket(SOCKET sock) {
    SOCKET base = INVALID_SOCKET;
    DWORD bytes = 0;
    if (WSAIoctl(sock, TZR_SIO_BASE_HANDLE, NULL, 0, &base, sizeof base, &bytes, NULL, NULL) == 0
        && base != INVALID_SOCKET) {
        return (HANDLE)base;
    }
    if (WSAIoctl(sock, TZR_SIO_BSP_HANDLE_POLL, NULL, 0, &base, sizeof base, &bytes, NULL, NULL) == 0
        && base != INVALID_SOCKET) {
        return (HANDLE)base;
    }
    if (WSAIoctl(sock, TZR_SIO_BSP_HANDLE, NULL, 0, &base, sizeof base, &bytes, NULL, NULL) == 0
        && base != INVALID_SOCKET) {
        return (HANDLE)base;
    }
    return (HANDLE)sock;
}
#endif /* TZ_NET_WINSOCK */

#endif
