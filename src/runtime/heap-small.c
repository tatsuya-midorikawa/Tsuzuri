/* The size-class allocator of `--allocator small` (PM05 Phase 2), native 64-bit targets only.
   generate_heap.py turns this file into heap-small.ll; tests/heap_small_test.c includes it
   as it is. It needs only malloc, realloc, free, memcpy, and memset, no thread library, and
   no system call that the C library does not wrap.

   Requests of 0 to 512 bytes are served from 32 size classes of 16-byte steps (class
   c holds blocks of 16 * (c + 1) bytes); everything larger goes to malloc, realloc, and free.
   A block has no header. Its class is found from its address:

     a region is 1 MiB, 1 MiB aligned, cut from a malloc(2 MiB) block, and holds blocks of
     one class; a two-level table (top[a >> 34], then a byte per region) tells whether an
     address lies in a region and of which class. An address that is not registered, such as
     a malloc block or a pointer of the C library's own, is freed with free.

   Each thread keeps a cache of free blocks per class (a LIFO list and its count) behind one
   thread-local pointer. A cache that runs dry takes one chain of `batch` = 4096 / block
   blocks from the class's central stack, or cuts a fresh chain from the region's untouched
   part; a cache that holds more than 2 * batch blocks gives its newest batch back. The
   central stack of a class is guarded by a try-lock: a thread that finds it held never waits.
   A refill then falls back to malloc (a block the registry does not know, freed with free
   later), and a flush keeps its blocks and tries again at the next free. A block is not
   owned by a thread, so a block freed by another thread goes into the caller's cache.

   Memory is never returned to the system. A thread that ends keeps its cache (a class holds at
   most 2 * batch + 1 blocks, about 264 KiB in all, more only while another thread holds the lock
   of a class): the blocks stay counted but nothing uses them again.

   Every object that carries this code shares one allocator state through the pointer
   tsuzuri_small_shared, which the linker merges (weak, hidden). Each object has its own thread-local
   pointer to its caches; a cache is just a list of blocks, so any cache can hold any block. */
typedef unsigned char tsuzuri_small_u8;
typedef unsigned int tsuzuri_small_u32;
typedef unsigned long long tsuzuri_small_u64;
typedef __SIZE_TYPE__ tsuzuri_small_usize;
typedef __UINTPTR_TYPE__ tsuzuri_small_uptr;

void *malloc(tsuzuri_small_usize);
void *realloc(void *, tsuzuri_small_usize);
void free(void *);

#if defined(_WIN32)
#define TZ_SMALL_HIDDEN
#else
#define TZ_SMALL_HIDDEN __attribute__((visibility("hidden")))
#endif

#define TZ_SMALL_CLASSES 32
#define TZ_SMALL_MAX 512
#define TZ_SMALL_BATCH_BYTES 4096
#define TZ_SMALL_REGION_SHIFT 20
#define TZ_SMALL_REGION ((tsuzuri_small_usize)1 << TZ_SMALL_REGION_SHIFT)
#define TZ_SMALL_LEAF_SHIFT 14
#define TZ_SMALL_LEAF ((tsuzuri_small_usize)1 << TZ_SMALL_LEAF_SHIFT)
#define TZ_SMALL_TOP_SHIFT (TZ_SMALL_REGION_SHIFT + TZ_SMALL_LEAF_SHIFT)
#define TZ_SMALL_ADDRESS_BITS 48
#define TZ_SMALL_TOP ((tsuzuri_small_usize)1 << (TZ_SMALL_ADDRESS_BITS - TZ_SMALL_TOP_SHIFT))

struct tsuzuri_small_slot {
    void *head;
    tsuzuri_small_u32 count;
    tsuzuri_small_u32 limit;
};

struct tsuzuri_small_cache {
    struct tsuzuri_small_slot slot[TZ_SMALL_CLASSES];
    struct tsuzuri_small_cache *next;
};

/* One class of the central state. Padded so that two classes never share a cache line. */
struct tsuzuri_small_class {
    int lock;
    tsuzuri_small_u32 regions;
    tsuzuri_small_uptr bump;
    tsuzuri_small_uptr bump_end;
    void *chains;
    tsuzuri_small_u64 chain_count;
    tsuzuri_small_u64 carved;
} __attribute__((aligned(64)));

struct tsuzuri_small_state {
    tsuzuri_small_u8 *top[TZ_SMALL_TOP];
    struct tsuzuri_small_cache *caches;
    tsuzuri_small_u64 leaves;
    int off;
    struct tsuzuri_small_class classes[TZ_SMALL_CLASSES];
};

static struct tsuzuri_small_state tsuzuri_small_own;
TZ_SMALL_HIDDEN struct tsuzuri_small_state *tsuzuri_small_shared = &tsuzuri_small_own;
static _Thread_local struct tsuzuri_small_cache *tsuzuri_small_tc;
/* Regions must lie below this address; the tests lower it to reach the fallback. */
static tsuzuri_small_uptr tsuzuri_small_limit = (tsuzuri_small_uptr)1 << TZ_SMALL_ADDRESS_BITS;

static inline tsuzuri_small_usize tsuzuri_small_block(tsuzuri_small_u32 class_index) {
    return ((tsuzuri_small_usize)class_index + 1) << 4;
}

static inline tsuzuri_small_u32 tsuzuri_small_batch(tsuzuri_small_u32 class_index) {
    return (tsuzuri_small_u32)(TZ_SMALL_BATCH_BYTES / tsuzuri_small_block(class_index));
}

/* The class of a request of 1 to 512 bytes; 0 bytes is served like 1. */
static inline tsuzuri_small_u32 tsuzuri_small_class_of(tsuzuri_small_usize size) {
    return (tsuzuri_small_u32)((size - (size != 0)) >> 4);
}

static inline int tsuzuri_small_try_lock(struct tsuzuri_small_class *state) {
    return !__atomic_exchange_n(&state->lock, 1, __ATOMIC_ACQUIRE);
}

static inline void tsuzuri_small_unlock(struct tsuzuri_small_class *state) {
    __atomic_store_n(&state->lock, 0, __ATOMIC_RELEASE);
}

/* 0 for an address outside the regions, else the class plus 1. */
static inline tsuzuri_small_u32 tsuzuri_small_lookup(tsuzuri_small_uptr address) {
    if (address >> TZ_SMALL_ADDRESS_BITS) return 0;
    tsuzuri_small_u8 *leaf = __atomic_load_n(&tsuzuri_small_shared->top[address >> TZ_SMALL_TOP_SHIFT], __ATOMIC_ACQUIRE);
    return leaf ? leaf[(address >> TZ_SMALL_REGION_SHIFT) & (TZ_SMALL_LEAF - 1)] : 0;
}

static int tsuzuri_small_register(tsuzuri_small_uptr region, tsuzuri_small_u32 value) {
    struct tsuzuri_small_state *shared = tsuzuri_small_shared;
    tsuzuri_small_u8 **entry = &shared->top[region >> TZ_SMALL_LEAF_SHIFT];
    tsuzuri_small_u8 *leaf = __atomic_load_n(entry, __ATOMIC_ACQUIRE);
    if (!leaf) {
        tsuzuri_small_u8 *fresh = malloc(TZ_SMALL_LEAF);
        if (!fresh) return 0;
        __builtin_memset(fresh, 0, TZ_SMALL_LEAF);
        if (__atomic_compare_exchange_n(entry, &leaf, fresh, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            leaf = fresh;
            __atomic_fetch_add(&shared->leaves, 1, __ATOMIC_RELAXED);
        } else {
            free(fresh);
        }
    }
    /* Only the thread that holds the class's lock writes this byte, before any block of the region exists. */
    leaf[region & (TZ_SMALL_LEAF - 1)] = (tsuzuri_small_u8)value;
    return 1;
}

/* Called with the class's lock held. */
static int tsuzuri_small_region(struct tsuzuri_small_class *state, tsuzuri_small_u32 class_index) {
    void *raw = malloc(2 * TZ_SMALL_REGION);
    if (!raw) return 0;
    tsuzuri_small_uptr base = ((tsuzuri_small_uptr)raw + TZ_SMALL_REGION - 1) & ~(tsuzuri_small_uptr)(TZ_SMALL_REGION - 1);
    if (base + TZ_SMALL_REGION > tsuzuri_small_limit) {
        __atomic_store_n(&tsuzuri_small_shared->off, 1, __ATOMIC_RELAXED);
        free(raw);
        return 0;
    }
    if (!tsuzuri_small_register(base >> TZ_SMALL_REGION_SHIFT, class_index + 1)) {
        free(raw);
        return 0;
    }
    tsuzuri_small_usize block = tsuzuri_small_block(class_index);
    tsuzuri_small_u32 batch = tsuzuri_small_batch(class_index);
    /* A whole number of chains, so that every chain in the central stack has `batch` blocks. */
    tsuzuri_small_usize blocks = (TZ_SMALL_REGION / block) / batch * batch;
    state->bump = base;
    state->bump_end = base + blocks * block;
    state->regions++;
    return 1;
}

/* A chain of one batch of blocks from the central stack or the region, or null when the lock is held
   or no region can be made. */
static void *tsuzuri_small_take(tsuzuri_small_u32 class_index) {
    struct tsuzuri_small_class *state = &tsuzuri_small_shared->classes[class_index];
    if (__atomic_load_n(&tsuzuri_small_shared->off, __ATOMIC_RELAXED) || !tsuzuri_small_try_lock(state)) return 0;
    void *chain = state->chains;
    if (chain) {
        state->chains = ((void **)chain)[1];
        state->chain_count--;
        tsuzuri_small_unlock(state);
        return chain;
    }
    if (state->bump == state->bump_end && !tsuzuri_small_region(state, class_index)) {
        tsuzuri_small_unlock(state);
        return 0;
    }
    tsuzuri_small_usize block = tsuzuri_small_block(class_index);
    tsuzuri_small_u32 batch = tsuzuri_small_batch(class_index);
    char *first = (char *)state->bump;
    state->bump += (tsuzuri_small_uptr)batch * block;
    state->carved += batch;
    tsuzuri_small_unlock(state);
    char *cursor = first;
    for (tsuzuri_small_u32 index = 1; index < batch; index++) {
        *(void **)cursor = cursor + block;
        cursor += block;
    }
    *(void **)cursor = 0;
    return first;
}

static struct tsuzuri_small_cache *tsuzuri_small_cache_new(void) {
    struct tsuzuri_small_cache *cache = malloc(sizeof *cache);
    if (!cache) return 0;
    __builtin_memset(cache, 0, sizeof *cache);
    for (tsuzuri_small_u32 index = 0; index < TZ_SMALL_CLASSES; index++) cache->slot[index].limit = 2 * tsuzuri_small_batch(index);
    struct tsuzuri_small_state *shared = tsuzuri_small_shared;
    /* cache->next is null; a failed exchange stores the current head there. */
    while (!__atomic_compare_exchange_n(&shared->caches, &cache->next, cache, 1, __ATOMIC_RELEASE, __ATOMIC_RELAXED)) {
    }
    tsuzuri_small_tc = cache;
    return cache;
}

__attribute__((noinline, cold)) static void *tsuzuri_small_alloc_slow(tsuzuri_small_usize size) {
    tsuzuri_small_u32 class_index = tsuzuri_small_class_of(size);
    struct tsuzuri_small_cache *cache = tsuzuri_small_tc ? tsuzuri_small_tc : tsuzuri_small_cache_new();
    void *chain = cache ? tsuzuri_small_take(class_index) : 0;
    if (!chain) return malloc(size);
    struct tsuzuri_small_slot *slot = &cache->slot[class_index];
    slot->head = *(void **)chain;
    slot->count = slot->limit / 2 - 1;
    return chain;
}

/* Gives the newest `batch` blocks of a cache that holds more than 2 * batch of them to the central stack. */
__attribute__((noinline, cold)) static void tsuzuri_small_flush(struct tsuzuri_small_slot *slot, tsuzuri_small_u32 class_index) {
    struct tsuzuri_small_class *state = &tsuzuri_small_shared->classes[class_index];
    if (!tsuzuri_small_try_lock(state)) return;
    tsuzuri_small_u32 batch = slot->limit / 2;
    void *first = slot->head;
    void *last = first;
    for (tsuzuri_small_u32 index = 1; index < batch; index++) last = *(void **)last;
    slot->head = *(void **)last;
    slot->count -= batch;
    *(void **)last = 0;
    ((void **)first)[1] = state->chains;
    state->chains = first;
    state->chain_count++;
    tsuzuri_small_unlock(state);
}

__attribute__((noinline, cold)) static void tsuzuri_small_free_slow(void *pointer, tsuzuri_small_u32 class_index) {
    struct tsuzuri_small_cache *cache = tsuzuri_small_cache_new();
    if (!cache) return;
    struct tsuzuri_small_slot *slot = &cache->slot[class_index];
    *(void **)pointer = 0;
    slot->head = pointer;
    slot->count = 1;
}

TZ_SMALL_HIDDEN void *tsuzuri_small_alloc(tsuzuri_small_usize size) {
    if (size > TZ_SMALL_MAX) return malloc(size);
    struct tsuzuri_small_cache *cache = tsuzuri_small_tc;
    if (cache) {
        struct tsuzuri_small_slot *slot = &cache->slot[tsuzuri_small_class_of(size)];
        void *block = slot->head;
        if (block) {
            slot->head = *(void **)block;
            slot->count--;
            return block;
        }
    }
    return tsuzuri_small_alloc_slow(size);
}

TZ_SMALL_HIDDEN void tsuzuri_small_free(void *pointer) {
    tsuzuri_small_u32 found = tsuzuri_small_lookup((tsuzuri_small_uptr)pointer);
    if (!found) {
        free(pointer);
        return;
    }
    struct tsuzuri_small_cache *cache = tsuzuri_small_tc;
    if (!cache) {
        tsuzuri_small_free_slow(pointer, found - 1);
        return;
    }
    struct tsuzuri_small_slot *slot = &cache->slot[found - 1];
    *(void **)pointer = slot->head;
    slot->head = pointer;
    if (++slot->count > slot->limit) tsuzuri_small_flush(slot, found - 1);
}

/* A block of a class stays where it is if the new size has the same class, otherwise it moves.
   A block that is not in a region stays with the C library. new_size 0 frees. */
TZ_SMALL_HIDDEN void *tsuzuri_small_realloc(void *old, tsuzuri_small_usize size) {
    if (!old) return tsuzuri_small_alloc(size);
    if (size == 0) {
        tsuzuri_small_free(old);
        return 0;
    }
    tsuzuri_small_u32 found = tsuzuri_small_lookup((tsuzuri_small_uptr)old);
    if (!found) return realloc(old, size);
    if (size <= TZ_SMALL_MAX && tsuzuri_small_class_of(size) == found - 1) return old;
    void *fresh = tsuzuri_small_alloc(size);
    if (!fresh) return 0;
    tsuzuri_small_usize block = tsuzuri_small_block(found - 1);
    __builtin_memcpy(fresh, old, block < size ? block : size);
    tsuzuri_small_free(old);
    return fresh;
}

/* For the tests only; generated code never calls it, and the threads that allocate must have stopped.
   out[0] bytes cut from regions, out[1] bytes in the central stacks and the caches (equal to out[0]
   once every block was freed), out[2] regions, out[3] caches, out[4] bytes of the allocator's own
   malloc blocks that are never freed (regions, leaves, and caches). */
TZ_SMALL_HIDDEN void tsuzuri_small_stats(tsuzuri_small_u64 *out) {
    struct tsuzuri_small_state *shared = tsuzuri_small_shared;
    tsuzuri_small_u64 carved = 0, stocked = 0, regions = 0, caches = 0;
    for (tsuzuri_small_u32 index = 0; index < TZ_SMALL_CLASSES; index++) {
        struct tsuzuri_small_class *state = &shared->classes[index];
        tsuzuri_small_u64 block = tsuzuri_small_block(index);
        while (!tsuzuri_small_try_lock(state)) {
        }
        carved += state->carved * block;
        stocked += state->chain_count * tsuzuri_small_batch(index) * block;
        regions += state->regions;
        tsuzuri_small_unlock(state);
    }
    for (struct tsuzuri_small_cache *cache = __atomic_load_n(&shared->caches, __ATOMIC_ACQUIRE); cache; cache = cache->next) {
        caches++;
        for (tsuzuri_small_u32 index = 0; index < TZ_SMALL_CLASSES; index++) stocked += (tsuzuri_small_u64)cache->slot[index].count * tsuzuri_small_block(index);
    }
    out[0] = carved;
    out[1] = stocked;
    out[2] = regions;
    out[3] = caches;
    out[4] = regions * 2 * TZ_SMALL_REGION + __atomic_load_n(&shared->leaves, __ATOMIC_RELAXED) * TZ_SMALL_LEAF + caches * sizeof(struct tsuzuri_small_cache);
}
