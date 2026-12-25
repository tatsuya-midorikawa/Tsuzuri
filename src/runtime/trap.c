/* Trap boundary runtime (E14 Phase 2), embedded into `--trap-mode return` objects.
   A boundary is one tsuzuri_try_<name> call: the first trap inside it longjmps back, every
   allocation made since the call is freed, and the host gets status 1. Tsuzuri code never
   unwinds, so no destructor is skipped; the runtime releases its own locks before any callback
   runs, and the one lock that Tsuzuri code holds while it runs, Mutex.with_lock's, is released
   by the boundary through `tsuzuri_boundary_hooks` (F10, GB36), which saves the caller thread's
   state on entry and restores it (releasing only the locks taken inside the boundary) on trap.
   A domain (B10, `Domain.run`) is the same frame for the call of a pure closure; it nests inside
   a boundary or another domain. */
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
typedef SRWLOCK tz_lock;
#define TZ_LOCK_STATIC_INIT SRWLOCK_INIT
#define TZ_LOCK_INIT(lock) InitializeSRWLock(lock)
#define TZ_LOCK_DESTROY(lock) ((void)(lock))
#define TZ_LOCK(lock) AcquireSRWLockExclusive(lock)
#define TZ_UNLOCK(lock) ReleaseSRWLockExclusive(lock)
#else
#include <pthread.h>
typedef pthread_mutex_t tz_lock;
#define TZ_LOCK_STATIC_INIT PTHREAD_MUTEX_INITIALIZER
#define TZ_LOCK_INIT(lock) pthread_mutex_init(lock, NULL)
#define TZ_LOCK_DESTROY(lock) pthread_mutex_destroy(lock)
#define TZ_LOCK(lock) pthread_mutex_lock(lock)
#define TZ_UNLOCK(lock) pthread_mutex_unlock(lock)
#endif
#include <setjmp.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#if defined(__APPLE__)
#include <malloc/malloc.h>
#endif

/* A trap leaves a boundary or a domain by a jump that must not touch the signal mask: the setjmp
   of macOS saves it with a system call (370 ns for an empty domain against 40 ns, measured), so
   macOS uses sigsetjmp(env, 0). The setjmp of glibc and musl already leaves the mask alone, and
   their sigsetjmp needs feature macros that a host which includes this file after its own headers
   may not have; Windows has no sigsetjmp, and its longjmp lets the OS unwinder walk the .pdata
   frames that uwtable emits (W07, W35). */
#if defined(__APPLE__)
typedef sigjmp_buf tz_jump;
#define TZ_SETJMP(env) sigsetjmp(env, 0)
#define TZ_LONGJMP(env) siglongjmp(env, 1)
#else
typedef jmp_buf tz_jump;
#define TZ_SETJMP(env) setjmp(env)
#define TZ_LONGJMP(env) longjmp(env, 1)
#endif

#ifndef TZ_TRAP_API
#if defined(_WIN32)
#define TZ_TRAP_API
#else
#define TZ_TRAP_API __attribute__((weak, visibility("hidden")))
#endif
#endif
#ifndef TZ_TRAP_MALLOC
#define TZ_TRAP_MALLOC malloc
#endif
#ifndef TZ_TRAP_FREE
#define TZ_TRAP_FREE free
#endif
#ifndef TZ_TRAP_REALLOC
#define TZ_TRAP_REALLOC realloc
#endif
#ifndef TZ_TRAP_STATE_MALLOC
#define TZ_TRAP_STATE_MALLOC malloc
#endif
#ifndef TZ_TRAP_STATE_FREE
#define TZ_TRAP_STATE_FREE free
#endif

#ifndef TSUZURI_TRAP_INFO_DEFINED
#define TSUZURI_TRAP_INFO_DEFINED
typedef struct {
    uint32_t site;
    uint32_t kind;
} tsuzuri_trap_info;
#endif

#ifndef TSUZURI_TRAP_HOOKS_DEFINED
#define TSUZURI_TRAP_HOOKS_DEFINED
#define TZ_TRAP_HOOKS_PRESENT 1
/* Five pointers, as the IR of the host ABI reads them (`[5 x ptr]`, src/llvm_abi.rs): the public
   tsuzuri_alloc and tsuzuri_free call `allocate` and `release` when they are set, and `@tz.abi.take`
   in an ordinary native object calls `disown` when a buffer crosses into code outside the boundary
   (GC80). Slot 2 was the second hook of the task pool, which TZ12 removed. */
struct tz_trap_hooks {
    void *(*owner)(void);
    void (*disown)(void *);
    void *reserved;
    void *(*allocate)(size_t);
    void (*release)(void *);
};
#if defined(_WIN32)
struct tz_trap_hooks tsuzuri_trap_hooks;
#else
__attribute__((weak, visibility("hidden"))) struct tz_trap_hooks tsuzuri_trap_hooks;
#endif
#endif

/* The runtime of Mutex.with_lock and tzroutines (tzroutine.c, TZ12, GB36) installs this when it
   starts: `enter` records the caller thread's state before setjmp, and `abandon` restores it after
   a trap that a boundary caught (releasing only the locks taken inside the boundary). */
#ifndef TSUZURI_BOUNDARY_HOOKS_DEFINED
#define TSUZURI_BOUNDARY_HOOKS_DEFINED
#define TZ_BOUNDARY_HOOKS_PRESENT 1
typedef struct {
    void *spawn_scope;
    uint32_t held_count;
    uint32_t locks;
    int32_t syscall_depth;
    int32_t host_depth;
    int32_t outside;
} tsuzuri_boundary_state;
struct tz_boundary_hooks {
    _Atomic(void (*)(tsuzuri_boundary_state *)) enter;
    _Atomic(void (*)(const tsuzuri_boundary_state *)) abandon;
};
#if defined(_WIN32)
struct tz_boundary_hooks tsuzuri_boundary_hooks;
#else
__attribute__((weak, visibility("hidden"))) struct tz_boundary_hooks tsuzuri_boundary_hooks;
#endif
#endif

struct tz_block;

/* The owner of the blocks allocated while one tsuzuri_try_<name> call runs (Parallel runs on the
   calling thread inside it). */
struct tz_boundary {
    tz_lock lock;
    struct tz_block *volatile blocks;
    struct tz_block **volatile buckets;
    size_t capacity;
    size_t count;
    int is_boundary;
    int registered;
    size_t shard;
    struct tz_boundary *active_prev;
    struct tz_boundary *active_next;
};

/* GC80: active boundaries (never `Domain.run` domains, whose bodies cannot call externs) are
   registered here on their first tracked block so `tsuzuri_tracked_release`, `disown`, and `adopt`
   on another thread can untrack blocks before freeing them. Lock order: shard lock, then owner lock. */
#define TZ_ACTIVE_SHARDS 64
struct tz_active_shard {
    tz_lock lock;
    struct tz_boundary *head;
    _Atomic(size_t) count;
};
#define TZ_SHARD_INIT { TZ_LOCK_STATIC_INIT, NULL, 0 }
#define TZ_SHARD_INIT8 TZ_SHARD_INIT, TZ_SHARD_INIT, TZ_SHARD_INIT, TZ_SHARD_INIT, TZ_SHARD_INIT, TZ_SHARD_INIT, TZ_SHARD_INIT, TZ_SHARD_INIT
static struct tz_active_shard tz_active[TZ_ACTIVE_SHARDS] = {
    TZ_SHARD_INIT8, TZ_SHARD_INIT8, TZ_SHARD_INIT8, TZ_SHARD_INIT8,
    TZ_SHARD_INIT8, TZ_SHARD_INIT8, TZ_SHARD_INIT8, TZ_SHARD_INIT8,
};

static size_t tz_active_shard_index(const struct tz_boundary *boundary) {
    uintptr_t bits = (uintptr_t)boundary >> 6;
    return (size_t)(bits ^ (bits >> 6)) & (TZ_ACTIVE_SHARDS - 1);
}

static void tz_boundary_ensure_registered(struct tz_boundary *boundary) {
    if (!boundary->is_boundary || boundary->registered) return;
    size_t index = tz_active_shard_index(boundary);
    struct tz_active_shard *shard = &tz_active[index];
    TZ_LOCK(&shard->lock);
    boundary->shard = index;
    boundary->active_prev = NULL;
    boundary->active_next = shard->head;
    if (shard->head) shard->head->active_prev = boundary;
    shard->head = boundary;
    boundary->registered = 1;
    atomic_fetch_add_explicit(&shard->count, 1, memory_order_release);
    TZ_UNLOCK(&shard->lock);
}

static void tz_boundary_unregister(struct tz_boundary *boundary) {
    if (!boundary->registered) return;
    struct tz_active_shard *shard = &tz_active[boundary->shard];
    TZ_LOCK(&shard->lock);
    if (boundary->active_prev) boundary->active_prev->active_next = boundary->active_next;
    else shard->head = boundary->active_next;
    if (boundary->active_next) boundary->active_next->active_prev = boundary->active_prev;
    boundary->active_prev = NULL;
    boundary->active_next = NULL;
    boundary->registered = 0;
    atomic_fetch_sub_explicit(&shard->count, 1, memory_order_release);
    TZ_UNLOCK(&shard->lock);
}

struct tz_block {
    struct tz_block *prev;
    struct tz_block *next;
    struct tz_block *bucket_next;
    void *pointer;
};

struct tz_frame {
    tz_jump env;
    struct tz_boundary *owner;
    struct tz_frame *outer;
    volatile uint32_t site;
    volatile uint32_t kind;
};

static _Thread_local struct tz_frame *tz_frame;

TZ_TRAP_API
void tsuzuri_trap_raise(uint32_t site, uint32_t kind) {
    struct tz_frame *frame = tz_frame;
    if (!frame) return;
    frame->site = site;
    frame->kind = kind;
    TZ_LONGJMP(frame->env);
}

/* The boundary or domain that this thread runs in, or NULL (Parallel runs on the caller inside one). */
TZ_TRAP_API
void *tsuzuri_boundary_owner(void) {
    return tz_frame ? tz_frame->owner : NULL;
}

static void tz_boundary_release(struct tz_boundary *boundary, int discard) {
    struct tz_block *block = boundary->blocks;
    boundary->blocks = NULL;
    while (block) {
        struct tz_block *next = block->next;
        if (discard) {
            TZ_TRAP_FREE(block->pointer);
        }
        TZ_TRAP_FREE(block);
        block = next;
    }
    TZ_TRAP_FREE(boundary->buckets);
    boundary->buckets = NULL;
}

/* 0: finished, 1: trapped (`trap` filled), 2: this thread is already inside a boundary. */
TZ_TRAP_API
int32_t tsuzuri_boundary_run(void (*thunk)(void *), void *argument, tsuzuri_trap_info *trap) {
    if (tz_frame) return 2;
    /* Off the stack: code that runs after setjmp changes it, and an automatic object changed
       since setjmp is indeterminate once longjmp returns here. */
    struct tz_boundary *volatile boundary = TZ_TRAP_STATE_MALLOC(sizeof *boundary);
    if (!boundary) abort();
    TZ_LOCK_INIT(&boundary->lock);
    boundary->blocks = NULL;
    boundary->buckets = NULL;
    boundary->capacity = 0;
    boundary->count = 0;
    boundary->is_boundary = 1;
    boundary->registered = 0;
    boundary->shard = 0;
    boundary->active_prev = NULL;
    boundary->active_next = NULL;
    tsuzuri_boundary_state saved = { NULL, 0, 0, 0, 0, 1 };
    void (*enter)(tsuzuri_boundary_state *) =
        atomic_load_explicit(&tsuzuri_boundary_hooks.enter, memory_order_acquire);
    if (enter) enter(&saved);
    struct tz_frame frame;
    frame.owner = boundary;
    frame.outer = NULL;
    frame.site = 0;
    frame.kind = 0;
    tz_frame = &frame;
    int32_t trapped = 0;
    if (TZ_SETJMP(frame.env) == 0) thunk(argument);
    else trapped = 1;
    tz_frame = NULL;
    if (trapped) {
        void (*abandon)(const tsuzuri_boundary_state *) =
            atomic_load_explicit(&tsuzuri_boundary_hooks.abandon, memory_order_acquire);
        if (abandon) abandon(&saved);
    }
    /* A finished call hands what is left (results the host owns) over; a trapped one drops it all. */
    tz_boundary_unregister(boundary);
    tz_boundary_release(boundary, trapped);
    TZ_LOCK_DESTROY(&boundary->lock);
    TZ_TRAP_STATE_FREE(boundary);
    if (trapped && trap) {
        trap->site = frame.site;
        trap->kind = frame.kind;
    }
    return trapped;
}

static size_t tz_block_bucket(void *pointer, size_t capacity) {
    uintptr_t bits = (uintptr_t)pointer >> 4;
    return (size_t)(bits ^ (bits >> 12)) & (capacity - 1);
}

static struct tz_block **tz_block_slot(struct tz_boundary *owner, void *pointer) {
    struct tz_block **slot = &owner->buckets[tz_block_bucket(pointer, owner->capacity)];
    while (*slot && (*slot)->pointer != pointer) slot = &(*slot)->bucket_next;
    return slot;
}

static struct tz_block *tz_block_track(struct tz_boundary *owner, void *pointer) {
    struct tz_block *block = TZ_TRAP_MALLOC(sizeof *block);
    if (!block) return NULL;
    if (owner->count == owner->capacity) {
        if (owner->capacity > SIZE_MAX / sizeof(struct tz_block *) / 2) {
            TZ_TRAP_FREE(block);
            return NULL;
        }
        size_t capacity = owner->capacity ? owner->capacity * 2 : 16;
        struct tz_block **buckets = TZ_TRAP_MALLOC(capacity * sizeof *buckets);
        if (!buckets) {
            TZ_TRAP_FREE(block);
            return NULL;
        }
        memset(buckets, 0, capacity * sizeof *buckets);
        for (struct tz_block *entry = owner->blocks; entry; entry = entry->next) {
            size_t slot = tz_block_bucket(entry->pointer, capacity);
            entry->bucket_next = buckets[slot];
            buckets[slot] = entry;
        }
        TZ_TRAP_FREE(owner->buckets);
        owner->buckets = buckets;
        owner->capacity = capacity;
    }
    block->pointer = pointer;
    block->prev = NULL;
    block->next = owner->blocks;
    if (owner->blocks) owner->blocks->prev = block;
    owner->blocks = block;
    size_t slot = tz_block_bucket(pointer, owner->capacity);
    block->bucket_next = owner->buckets[slot];
    owner->buckets[slot] = block;
    ++owner->count;
    return block;
}

static struct tz_block *tz_block_untrack(struct tz_boundary *owner, void *pointer) {
    if (owner->capacity == 0) return NULL;
    struct tz_block **slot = tz_block_slot(owner, pointer);
    struct tz_block *block = *slot;
    if (!block) return NULL;
    *slot = block->bucket_next;
    if (block->prev) block->prev->next = block->next;
    else owner->blocks = block->next;
    if (block->next) block->next->prev = block->prev;
    --owner->count;
    return block;
}

/* B10: what a finished domain leaves behind (the result of its closure) becomes the property of
   the boundary or domain that encloses it, so that a later trap there frees it; with none around,
   the blocks are plain heap blocks of the program. */
static void tz_domain_hand_over(struct tz_boundary *domain, struct tz_boundary *outer) {
    struct tz_block *block = domain->blocks;
    domain->blocks = NULL;
    if (outer && block) tz_boundary_ensure_registered(outer);
    while (block) {
        struct tz_block *next = block->next;
        if (outer) {
            TZ_LOCK(&outer->lock);
            struct tz_block *moved = tz_block_track(outer, block->pointer);
            TZ_UNLOCK(&outer->lock);
            if (!moved) abort();
        }
        TZ_TRAP_FREE(block);
        block = next;
    }
    TZ_TRAP_FREE(domain->buckets);
    domain->buckets = NULL;
}

/* B10: 0: the closure finished (the blocks that are left belong to the caller), 1: it trapped
   (`trap` is filled and every block allocated inside is freed). Unlike tsuzuri_boundary_run it
   nests: a domain may run inside a boundary or another domain, and a trap goes to
   the innermost frame. It never calls tsuzuri_boundary_hooks.abandon: a lock that the caller holds
   is not the domain's to release (a pure closure takes none). */
TZ_TRAP_API
int32_t tsuzuri_domain_run(void (*thunk)(void *), void *argument, tsuzuri_trap_info *trap) {
    /* Off the stack, for the reason given in tsuzuri_boundary_run. */
    struct tz_boundary *volatile domain = TZ_TRAP_STATE_MALLOC(sizeof *domain);
    if (!domain) abort();
    TZ_LOCK_INIT(&domain->lock);
    domain->blocks = NULL;
    domain->buckets = NULL;
    domain->capacity = 0;
    domain->count = 0;
    domain->is_boundary = 0;
    domain->registered = 0;
    domain->shard = 0;
    domain->active_prev = NULL;
    domain->active_next = NULL;
    struct tz_frame frame;
    frame.owner = domain;
    frame.outer = tz_frame;
    frame.site = 0;
    frame.kind = 0;
    tz_frame = &frame;
    int32_t trapped = 0;
    if (TZ_SETJMP(frame.env) == 0) thunk(argument);
    else trapped = 1;
    tz_frame = frame.outer;
    if (trapped) tz_boundary_release(domain, 1);
    else tz_domain_hand_over(domain, frame.outer ? frame.outer->owner : NULL);
    TZ_LOCK_DESTROY(&domain->lock);
    TZ_TRAP_STATE_FREE(domain);
    if (trapped && trap) {
        trap->site = frame.site;
        trap->kind = frame.kind;
    }
    return trapped;
}

TZ_TRAP_API
void *tsuzuri_tracked_malloc(size_t size) {
    void *pointer = TZ_TRAP_MALLOC(size);
    if (!pointer) return NULL;
    struct tz_boundary *owner = tz_frame ? tz_frame->owner : NULL;
    if (owner) {
        tz_boundary_ensure_registered(owner);
        TZ_LOCK(&owner->lock);
        struct tz_block *block = tz_block_track(owner, pointer);
        TZ_UNLOCK(&owner->lock);
        if (!block) {
            TZ_TRAP_FREE(pointer);
            return NULL;
        }
    }
    return pointer;
}

/* B10: the tracking block of `pointer` in the innermost frame that tracks it, removed from its owner. */
static struct tz_block *tz_untrack_chain(void *pointer) {
    for (struct tz_frame *frame = tz_frame; frame; frame = frame->outer) {
        struct tz_boundary *owner = frame->owner;
        TZ_LOCK(&owner->lock);
        struct tz_block *block = tz_block_untrack(owner, pointer);
        TZ_UNLOCK(&owner->lock);
        if (block) return block;
    }
    return NULL;
}

static struct tz_block *tz_untrack_elsewhere(void *pointer, struct tz_boundary *skip) {
    for (size_t index = 0; index < TZ_ACTIVE_SHARDS; ++index) {
        struct tz_active_shard *shard = &tz_active[index];
        if (atomic_load_explicit(&shard->count, memory_order_acquire) == 0) continue;
        TZ_LOCK(&shard->lock);
        for (struct tz_boundary *owner = shard->head; owner; owner = owner->active_next) {
            if (owner == skip) continue;
            TZ_LOCK(&owner->lock);
            struct tz_block *block = tz_block_untrack(owner, pointer);
            TZ_UNLOCK(&owner->lock);
            if (block) {
                TZ_UNLOCK(&shard->lock);
                return block;
            }
        }
        TZ_UNLOCK(&shard->lock);
    }
    return NULL;
}

static struct tz_block *tz_untrack_any(void *pointer) {
    struct tz_block *block = tz_untrack_chain(pointer);
    if (block) return block;
    return tz_untrack_elsewhere(pointer, tz_frame ? tz_frame->owner : NULL);
}

TZ_TRAP_API
void tsuzuri_tracked_free(void *pointer) {
    if (!pointer) return;
    if (tz_frame) TZ_TRAP_FREE(tz_untrack_chain(pointer));
    TZ_TRAP_FREE(pointer);
}

/* GC80: removes `pointer` from whichever active boundary tracks it without freeing it. */
TZ_TRAP_API
void tsuzuri_tracked_disown(void *pointer) {
    if (!pointer) return;
    TZ_TRAP_FREE(tz_untrack_any(pointer));
}

/* GC80: public `tsuzuri_free` path — untracks from any thread's boundary before freeing. */
TZ_TRAP_API
void tsuzuri_tracked_release(void *pointer) {
    if (!pointer) return;
    TZ_TRAP_FREE(tz_untrack_any(pointer));
    TZ_TRAP_FREE(pointer);
}

/* GC80: moves `pointer` from any other boundary into the current thread's innermost frame.
   Returns 0 after freeing `pointer` if tracking metadata allocation fails. */
TZ_TRAP_API
int32_t tsuzuri_tracked_adopt(void *pointer) {
    if (!pointer) return 1;
    struct tz_boundary *owner = tz_frame ? tz_frame->owner : NULL;
    if (!owner) {
        TZ_TRAP_FREE(tz_untrack_any(pointer));
        return 1;
    }
    TZ_LOCK(&owner->lock);
    int present = owner->capacity != 0 && *tz_block_slot(owner, pointer) != NULL;
    TZ_UNLOCK(&owner->lock);
    if (present) return 1;
    TZ_TRAP_FREE(tz_untrack_any(pointer));
    tz_boundary_ensure_registered(owner);
    TZ_LOCK(&owner->lock);
    struct tz_block *block = tz_block_track(owner, pointer);
    TZ_UNLOCK(&owner->lock);
    if (!block) {
        TZ_TRAP_FREE(pointer);
        return 0;
    }
    return 1;
}

static void *tz_trap_realloc_raw(void *pointer, size_t size) {
#if defined(__APPLE__)
    /* GA53 / GA28: macOS libc realloc retains freed pages of large blocks grown in place.
       Move blocks of 1 MiB or more via malloc/memcpy/free while keeping tracking ownership unchanged. */
    size_t old_size = malloc_size(pointer);
    if (old_size >= 1048576u) {
        void *fresh = TZ_TRAP_MALLOC(size);
        if (!fresh) return NULL;
        memcpy(fresh, pointer, size < old_size ? size : old_size);
        TZ_TRAP_FREE(pointer);
        return fresh;
    }
#endif
    return TZ_TRAP_REALLOC(pointer, size);
}

TZ_TRAP_API
void *tsuzuri_tracked_realloc(void *pointer, size_t size) {
    if (!pointer) return tsuzuri_tracked_malloc(size);
    if (size == 0) {
        tsuzuri_tracked_free(pointer);
        return NULL;
    }
    struct tz_boundary *owner = tz_frame ? tz_frame->owner : NULL;
    if (!owner) return tz_trap_realloc_raw(pointer, size);
    /* B10: the block belongs to the innermost owner that tracks it; one that nobody tracks joins the innermost. */
    int found_tracked = 0;
    for (struct tz_frame *frame = tz_frame; frame; frame = frame->outer) {
        TZ_LOCK(&frame->owner->lock);
        int tracked = frame->owner->capacity != 0 && *tz_block_slot(frame->owner, pointer) != NULL;
        TZ_UNLOCK(&frame->owner->lock);
        if (tracked) {
            owner = frame->owner;
            found_tracked = 1;
            break;
        }
    }
    if (!found_tracked) tz_boundary_ensure_registered(owner);
    TZ_LOCK(&owner->lock);
    struct tz_block *block = owner->capacity ? *tz_block_slot(owner, pointer) : NULL;
    int added = block == NULL;
    if (added) block = tz_block_track(owner, pointer);
    if (!block) {
        TZ_UNLOCK(&owner->lock);
        return NULL;
    }
    struct tz_block **slot = tz_block_slot(owner, pointer);
    void *next = tz_trap_realloc_raw(pointer, size);
    if (next) {
        *slot = block->bucket_next;
        block->pointer = next;
        size_t bucket = tz_block_bucket(next, owner->capacity);
        block->bucket_next = owner->buckets[bucket];
        owner->buckets[bucket] = block;
    } else if (added) {
        TZ_TRAP_FREE(tz_block_untrack(owner, pointer));
    }
    TZ_UNLOCK(&owner->lock);
    return next;
}

__attribute__((constructor))
static void tz_boundary_install(void) {
    tsuzuri_trap_hooks = (struct tz_trap_hooks) {
        .owner = tsuzuri_boundary_owner,
        .disown = tsuzuri_tracked_disown,
        .allocate = tsuzuri_tracked_malloc,
        .release = tsuzuri_tracked_release,
    };
}
