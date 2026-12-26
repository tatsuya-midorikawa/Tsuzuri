#include <stdint.h>
#include <stdatomic.h>

typedef struct {
    atomic_uint failed;
    atomic_uint epoch;
    atomic_uint heap_mutex;
    atomic_uint queue_mutex;
    atomic_uint initialized;
    atomic_uint desired;
    atomic_uint ready;
} ThreadState;

static ThreadState state;
_Static_assert(sizeof(ThreadState) == 28, "host control layout");

/* What the threads that wait on the epoch have in common (F10): everything here is guarded by
   `queue_mutex`, and the host never reads it. `blocked` counts the threads that found nothing to do
   since the last progress event, `channel_waiters` those of them that wait on a channel. When all
   threads are blocked and one of them waits on a channel, no thread can ever change a channel
   again, and the waiters are told (`verdicts`). `idle` counts the workers that run no item, as in
   the native pool. `wake` says that the epoch moved and the threads that sleep on it are not yet
   notified. */
typedef struct {
    unsigned blocked;
    unsigned channel_waiters;
    unsigned verdicts;
    unsigned idle;
    unsigned wake;
} Waiting;

static Waiting waiting;

/* Every thread runs its own instance of the module, so a WebAssembly global is a thread-local
   variable that needs no TLS block: the lock that the thread holds, how many items it runs on
   top of one another while it waits on channels, the send count returned by a generated `waits`
   function (GB38), and the stack of blocked `recv` waits on this thread. */
__attribute__((address_space(1))) static uint32_t mutex_held;
__attribute__((address_space(1))) static uint32_t help_depth;
__attribute__((address_space(1))) static uint32_t recv_wait_top;
__attribute__((address_space(1))) uint64_t tsuzuri_waits_sends;

/* Set in waiting.channel_waiters when every thread blocked while unstarted chunks remained:
   one channel waiter is woken to help with any chunk (GB38). */
enum { HELP = 1u << 16, PARKED_CAP = 8 };
#define PARKED_BIT (1ULL << 63)

__attribute__((import_module("tsuzuri_threads"), import_name("spawn_workers")))
int32_t spawn_workers(int32_t desired);
__attribute__((import_module("tsuzuri_threads"), import_name("worker_ready")))
void worker_ready(int32_t worker_id);

static void check_failed(void) {
    if (atomic_load_explicit(&state.failed, memory_order_acquire)) __builtin_trap();
}

/* Wakes every thread that sleeps on the epoch: idle workers, joins, lock waiters and channel waiters.
   The host's `fail` bumps the same word, so each of them also wakes to trap when the pool failed. */
static void notify_all(void) {
    __builtin_wasm_memory_atomic_notify((int *)&state.epoch, UINT32_MAX);
}

static void lock(atomic_uint *mutex) {
    unsigned expected = 0;
    if (atomic_compare_exchange_strong_explicit(mutex, &expected, 1,
            memory_order_acquire, memory_order_relaxed)) {
        return;
    }
    for (;;) {
        check_failed();
        unsigned current = atomic_load_explicit(mutex, memory_order_relaxed);
        if (current == 0) {
            if (atomic_compare_exchange_weak_explicit(mutex, &current, 2,
                    memory_order_acquire, memory_order_relaxed)) {
                return;
            }
            continue;
        }
        if (current == 1) {
            if (!atomic_compare_exchange_weak_explicit(mutex, &current, 2,
                    memory_order_relaxed, memory_order_relaxed)) {
                continue;
            }
        }
        __builtin_wasm_memory_atomic_wait32((int *)mutex, 2, -1);
    }
}

static void unlock(atomic_uint *mutex) {
    if (atomic_fetch_and_explicit(mutex, 0x80000000u, memory_order_release) == 2) {
        __builtin_wasm_memory_atomic_notify((int *)mutex, UINT32_MAX);
    }
}

/* With `queue_mutex` held: something that a waiting thread waits for may have happened. Every
   registration of a blocked thread is void from here on, and a thread counts itself blocked again
   only after it saw the epoch move, so no thread is counted twice in one window. The epoch moves
   now, so that a thread that is about to sleep sees it; the sleepers are notified when the lock is
   released (`unlock_queue`), so that they do not wake to wait for a lock that this thread holds.
   Only an event that a sleeper waits for calls this: new work, the end of a group, a change of a
   channel and the release of a contended lock. An item that is done while others of its group still
   run wakes nobody, because every thread that is asleep waits for one of those events. */
static void progress(void) {
    waiting.blocked = 0;
    waiting.channel_waiters = 0;
    waiting.wake = 1;
    atomic_fetch_add_explicit(&state.epoch, 1, memory_order_release);
}

/* Releases `queue_mutex`, then notifies the sleepers if the critical section moved the epoch. */
static void unlock_queue(void) {
    unsigned wake = waiting.wake;
    waiting.wake = 0;
    unlock(&state.queue_mutex);
    if (wake) notify_all();
}

/* Sleeps on the epoch that the thread registered as blocked at, until it moves. A notify that comes
   for another reason, or late, finds the thread still registered and sends it back to sleep. The
   host's `fail` stores `failed` before it moves the epoch, so a thread that read the epoch after
   that move finds the flag at the check before the wait, and one that read an older epoch is not
   put to sleep by the wait: without the check, the first would wait on a word that never moves again. */
static void sleep_until_progress(unsigned epoch) {
    do {
        check_failed();
        __builtin_wasm_memory_atomic_wait32((int *)&state.epoch, (int)epoch, -1);
    } while (atomic_load_explicit(&state.epoch, memory_order_acquire) == epoch);
    check_failed();
}

/* The threads that can change a channel: all of them once the pool runs, the one before. */
static unsigned thread_count(void) {
    return atomic_load_explicit(&state.initialized, memory_order_acquire) == 2
        ? atomic_load_explicit(&state.desired, memory_order_relaxed) : 1;
}

static int has_unstarted(void);

/* With `queue_mutex` held: this thread is about to wait on the epoch with nothing to run. The last
   thread to block, when a channel waiter is among them, asks one waiter to help with any chunk if
   unstarted chunks remain, and otherwise reports the deadlock (GB38). */
static void register_blocked(int channel) {
    ++waiting.blocked;
    if (channel) ++waiting.channel_waiters;
    if (waiting.channel_waiters && waiting.blocked == thread_count()) {
        int ask = !(waiting.channel_waiters & HELP) && has_unstarted();
        if (!ask) ++waiting.verdicts;
        progress();
        if (ask) waiting.channel_waiters = HELP;
    }
}

void tsuzuri_threads_heap_lock(void) { lock(&state.heap_mutex); }
void tsuzuri_threads_heap_unlock(void) { unlock(&state.heap_mutex); }

uintptr_t tsuzuri_threads_control(void) { return (uintptr_t)&state; }

void tsuzuri_threads_init(uint32_t workers) {
    unsigned expected = 0;
    if (workers > 31 || !atomic_compare_exchange_strong_explicit(&state.desired,
            &expected, workers + 1, memory_order_release, memory_order_relaxed)) __builtin_trap();
}

static void start_pool(void) {
    unsigned expected = 0;
    if (atomic_compare_exchange_strong_explicit(&state.initialized, &expected, 1,
            memory_order_acq_rel, memory_order_acquire)) {
        unsigned requested = atomic_load_explicit(&state.desired, memory_order_acquire);
        if (!requested) __builtin_trap();
        // A worker that is starting is free to take an item.
        lock(&state.queue_mutex);
        waiting.idle = requested - 1;
        unlock_queue();
        if (spawn_workers((int32_t)(requested - 1)) != (int32_t)(requested - 1)) __builtin_trap();
        atomic_store_explicit(&state.initialized, 2, memory_order_release);
        lock(&state.queue_mutex);
        progress();
        unlock_queue();
    } else {
        for (;;) {
            unsigned epoch = atomic_load_explicit(&state.epoch, memory_order_acquire);
            check_failed();
            if (atomic_load_explicit(&state.initialized, memory_order_acquire) == 2) return;
            __builtin_wasm_memory_atomic_wait32((int *)&state.epoch, epoch, -1);
        }
    }
}

typedef struct Group {
    void (*run)(void *, uint64_t);
    uintptr_t (*waits)(void *, uint64_t);
    void *context;
    /* Fixed once the group is published. */
    uint64_t length;
    /* The next index to claim, taken with CAS and without `queue_mutex` while PARKED_BIT is clear.
       While chunks are parked in `parked[]`, PARKED_BIT is set so lock-free `claim` returns 0. */
    atomic_uint_least64_t next;
    /* The items that have not finished. A thread takes the items that it ran off once, when it stops,
       so the group is not over until every thread that claimed an item has let go of it. */
    atomic_uint_least64_t remaining;
    uint64_t parked[PARKED_CAP];
    uint32_t parked_count;
    struct Group *next_group;
} Group;

/* The groups that have not been joined, in the order they were submitted (the oldest first, as in
   the native pool), guarded by `queue_mutex`. */
static Group *groups;
static Group *groups_tail;

/* Claims the next unstarted item of `group` without the lock: 1 and its index, or 0 when the group
   has none left or has parked items (PARKED_BIT >= length). */
static int claim(Group *group, uint64_t *index) {
    uint64_t next = atomic_load_explicit(&group->next, memory_order_relaxed);
    while (next < group->length) {
        if (atomic_compare_exchange_weak_explicit(&group->next, &next, next + 1,
                memory_order_relaxed, memory_order_relaxed)) {
            *index = next;
            return 1;
        }
    }
    return 0;
}

/* With `queue_mutex` held: claims an unstarted index even while PARKED_BIT prevents lock-free claims. */
static int claim_under_lock(Group *group, uint64_t *index) {
    uint64_t next = atomic_load_explicit(&group->next, memory_order_relaxed);
    if (!(next & PARKED_BIT)) return claim(group, index);
    uint64_t raw = next & ~PARKED_BIT;
    if (raw >= group->length) return 0;
    *index = raw;
    atomic_store_explicit(&group->next, next + 1, memory_order_relaxed);
    return 1;
}

/* With `queue_mutex` held: takes one parked item of `group`, clearing PARKED_BIT when the last goes. */
static int take_parked(Group *group, uint64_t *index) {
    if (!group->parked_count) return 0;
    *index = group->parked[--group->parked_count];
    if (!group->parked_count) {
        atomic_fetch_and_explicit(&group->next, ~PARKED_BIT, memory_order_relaxed);
    }
    return 1;
}

/* With `queue_mutex` held: whether any live group has a parked or unstarted item. */
static int has_unstarted(void) {
    for (Group *group = groups; group; group = group->next_group) {
        if (group->parked_count > 0) return 1;
        if ((atomic_load_explicit(&group->next, memory_order_relaxed) & ~PARKED_BIT) < group->length) return 1;
    }
    return 0;
}

/* With `queue_mutex` held: claims an item of the oldest group that has a parked or unstarted one. */
static Group *claim_oldest(uint64_t *index) {
    Group *group = groups;
    while (group && !take_parked(group, index) && !claim_under_lock(group, index)) {
        group = group->next_group;
    }
    return group;
}

/* Runs the items of `group` that this thread can still claim, without the lock; how many it ran. A
   failed pool is noticed between the items, as it was when each item took the lock. */
static uint64_t drain(Group *group) {
    uint64_t done = 0, index;
    while (claim(group, &index)) {
        check_failed();
        group->run(group->context, index);
        ++done;
    }
    return done;
}

/* With `queue_mutex` held: takes `done` items that this thread ran off `remaining`. When they were the
   last, the joiner is told. A `worker` is idle again, in the same critical section, so that no thread
   which sees the group end finds a worker of it still counted as running. Nothing of the group may be
   touched after the lock is released: its joiner can return and free it. */
static void release(Group *group, uint64_t done, int worker) {
    int ended = atomic_fetch_sub_explicit(&group->remaining, done, memory_order_release) == done;
    if (worker) ++waiting.idle;
    if (ended) progress();
}

/* A worker's turn: joins the oldest group that has an unstarted item, runs items of it until none is
   left, and lets go of them in one critical section. Its first item is claimed under the lock, so the
   group outlives the worker's reads of it until it lets go. Returns 1 when it joined a group. When
   nothing is left to start it returns 0 and nothing ran: the worker is counted as blocked under the lock
   that found nothing, so that no item can appear between the two, and `*epoch` is the epoch to sleep on
   (`sleep_until_progress`). */
static int join_one(unsigned *epoch) {
    lock(&state.queue_mutex);
    uint64_t index;
    Group *group = claim_oldest(&index);
    if (!group) {
        *epoch = atomic_load_explicit(&state.epoch, memory_order_acquire);
        register_blocked(0);
        unlock_queue();
        return 0;
    }
    --waiting.idle;
    unlock_queue();
    group->run(group->context, index);
    uint64_t done = 1 + drain(group);
    lock(&state.queue_mutex);
    release(group, done, 1);
    unlock_queue();
    return 1;
}

static void submit(void (*run)(void *, uint64_t), uintptr_t (*waits)(void *, uint64_t), void *context, uint64_t length) {
    check_failed();
    start_pool();
    if (!length) return;
    if (length == 1) {
        run(context, 0);
        return;
    }
    Group group;
    group.run = run;
    group.waits = waits;
    group.context = context;
    group.length = length;
    group.parked_count = 0;
    group.next_group = 0;
    // Item 0 is this thread's, taken before the group is published, as in the native pool: no worker
    // can take every item before the thread that waits for the group has started one.
    atomic_init(&group.next, 1);
    atomic_init(&group.remaining, length);
    lock(&state.queue_mutex);
    if (groups_tail) groups_tail->next_group = &group;
    else groups = &group;
    groups_tail = &group;
    progress();
    unlock_queue();
    group.run(group.context, 0);
    // The joiner is this thread, so the last item needs no wakeup.
    (void)atomic_fetch_sub_explicit(&group.remaining, 1 + drain(&group), memory_order_acq_rel);
    for (;;) {
        check_failed();
        lock(&state.queue_mutex);
        if (atomic_load_explicit(&group.remaining, memory_order_acquire) == 0) break;
        uint64_t index;
        if (take_parked(&group, &index) || claim_under_lock(&group, &index)) {
            unlock_queue();
            group.run(group.context, index);
            uint64_t done = 1 + drain(&group);
            (void)atomic_fetch_sub_explicit(&group.remaining, done, memory_order_acq_rel);
            continue;
        }
        // With nothing of its own group to start, the thread waits for the join, which cannot change
        // a channel. The epoch is read under the lock that saw the group still running.
        unsigned epoch = atomic_load_explicit(&state.epoch, memory_order_acquire);
        register_blocked(0);
        unlock_queue();
        sleep_until_progress(epoch);
    }
    Group **link = &groups;
    Group *before = 0;
    while (*link != &group) {
        before = *link;
        link = &before->next_group;
    }
    *link = group.next_group;
    if (groups_tail == &group) groups_tail = before;
    unlock_queue();
}

void tsuzuri_task_parallel(void (*run)(void *, uint64_t), void *context, uint64_t length) {
    submit(run, 0, context, length);
}

void tsuzuri_task_parallel_waiting(void (*run)(void *, uint64_t), void *context, uint64_t length,
                                   uintptr_t (*waits)(void *, uint64_t)) {
    submit(run, waits, context, length);
}

void tsuzuri_task_parallel_worker(void (*run)(void *, uint64_t), void *context, uint64_t length) {
    check_failed();
    start_pool();
    if (!length) return;
    uint64_t workers = thread_count();
    if (length < workers) workers = length;
    submit(run, 0, context, workers);
}

void tsuzuri_task_parallel_worker_waiting(void (*run)(void *, uint64_t), void *context, uint64_t length,
                                          uintptr_t (*waits)(void *, uint64_t)) {
    check_failed();
    start_pool();
    if (!length) return;
    uint64_t workers = thread_count();
    if (length < workers) workers = length;
    submit(run, waits, context, workers);
}

/* Mutex.with_lock (F10). The lock word is the first field of a cell: 0 free, 1 held, 2 held and
   somebody may wait. A critical section never waits (the generated code refuses to nest a lock, to
   start parallel work or to run a channel operation inside one), so a waiter always gets the lock
   once its holder is done. A waiter waits on the epoch, as every other thread does, so the host's
   failure wakes it; the unlock that finds a waiter bumps the epoch after the waiter set the word
   to 2, so the waiter either sees the new epoch or is woken by it. */
int32_t tsuzuri_mutex_lock(void *cell) {
    if (mutex_held) return 1;
    atomic_uint *word = cell;
    unsigned expected = 0;
    if (!atomic_compare_exchange_strong_explicit(word, &expected, 1,
            memory_order_acquire, memory_order_relaxed)) {
        for (;;) {
            unsigned epoch = atomic_load_explicit(&state.epoch, memory_order_acquire);
            check_failed();
            if (atomic_exchange_explicit(word, 2, memory_order_acquire) == 0) break;
            __builtin_wasm_memory_atomic_wait32((int *)&state.epoch, epoch, -1);
        }
    }
    mutex_held = (uint32_t)(uintptr_t)cell;
    return 0;
}

void tsuzuri_mutex_unlock(void *cell) {
    mutex_held = 0;
    atomic_uint *word = cell;
    if (atomic_exchange_explicit(word, 0, memory_order_release) == 2) {
        lock(&state.queue_mutex);
        progress();
        unlock_queue();
    }
}

/* Nonzero when parallel work may start, or a channel operation may run: this thread holds no lock.
   There is no console to explain a refusal, so the caller traps. */
int32_t tsuzuri_mutex_parallel_ok(void) { return mutex_held == 0; }
int32_t tsuzuri_mutex_wait_ok(void) { return mutex_held == 0; }

/* Channel (F10 Phase 2): the block that the generated code allocates (src/llvm_sync.rs), as in the
   native runtime (src/runtime/tzroutine.c since TZ12). Every operation runs under `queue_mutex`, which also guards
   the counts of `waiting`, so that "every task is waiting" is decided on one consistent view. */
typedef struct {
    uint64_t capacity;
    uint64_t item_size;
    uint64_t head;
    uint64_t count;
    uint64_t senders;
    uint64_t receivers;
    uint64_t owners;
    uint64_t kept;
    uint64_t waiters[2];
} Channel;
enum { CHANNEL_ITEMS = 80 };
_Static_assert(sizeof(Channel) == CHANNEL_ITEMS, "channel block layout");

/* Stack record linking every blocked `recv` of the calling thread so a helped `send` can hand off
   the oldest buffered item without blocking (GB38). */
typedef struct RecvWait {
    Channel *channel;
    void *item;
    struct RecvWait *prev;
    uint32_t ready;
} RecvWait;

static unsigned char *channel_slot(Channel *channel, uint64_t offset) {
    uint64_t stride = channel->item_size ? channel->item_size : 1;
    uint64_t index = channel->head + offset;
    if (index >= channel->capacity) index -= channel->capacity;
    return (unsigned char *)channel + CHANNEL_ITEMS + index * stride;
}

/* With `queue_mutex` held: the state of a channel changed, which matters to the threads that wait on one. */
static void channel_changed(void) {
    if (waiting.channel_waiters) progress();
}

/* How many items a thread runs on top of one another while it waits on channels, which bounds the stack. */
enum { HELP_DEPTH = 16 };

static int fits(Channel *channel, uint64_t sends, unsigned threads) {
    if (!sends || sends > channel->capacity) return 0;
    uint64_t others = threads > 1 ? threads - 1 : 0;
    if (others && sends > (UINT64_MAX - 1) / others) return 0;
    uint64_t need = sends * others;
    uint64_t used = channel->count + channel->kept;
    if (used < channel->count || need > channel->capacity + 1 || used > channel->capacity + 1 - need) return 0;
    channel->kept += sends - 1;
    return 1;
}

/* With `queue_mutex` held: while other threads run, claim only a chunk proven not to stall on this
   waiter (no waits, or counted sends only to `from` that fit in the buffer); park others so free
   workers take them first (GB38). */
__attribute__((noinline, minsize))
static Group *claim_harmless(Channel *from, uint64_t *index, Channel **kept_channel, uint64_t *kept_amount) {
    unsigned threads = thread_count();
    for (Group *group = groups; group; group = group->next_group) {
        if (!group->waits) {
            if (take_parked(group, index) || claim_under_lock(group, index)) return group;
            continue;
        }
        for (uint32_t i = group->parked_count; i > 0; i--) {
            uint64_t candidate = group->parked[i - 1];
            uintptr_t wait = group->waits(group->context, candidate);
            if (wait == 0 || (from && wait == (uintptr_t)from && fits(from, tsuzuri_waits_sends, threads))) {
                group->parked[i - 1] = group->parked[--group->parked_count];
                if (!group->parked_count) {
                    atomic_fetch_and_explicit(&group->next, ~PARKED_BIT, memory_order_relaxed);
                }
                *index = candidate;
                if (wait != 0) {
                    *kept_channel = from;
                    *kept_amount = tsuzuri_waits_sends - 1;
                }
                return group;
            }
        }
        while (group->parked_count < PARKED_CAP && claim_under_lock(group, index)) {
            uintptr_t wait = group->waits(group->context, *index);
            if (wait == 0 || (from && wait == (uintptr_t)from && fits(from, tsuzuri_waits_sends, threads))) {
                if (wait != 0) {
                    *kept_channel = from;
                    *kept_amount = tsuzuri_waits_sends - 1;
                }
                return group;
            }
            if (!group->parked_count) {
                atomic_fetch_or_explicit(&group->next, PARKED_BIT, memory_order_relaxed);
            }
            group->parked[group->parked_count++] = *index;
        }
    }
    return 0;
}

/* With `queue_mutex` held: runs an unstarted item on top of this thread's work when no worker is
   free, restricting to harmless items while other threads still run (GB38). Returns 1 when the lock
   was released while the item ran; the lock is held again on return. */
__attribute__((noinline, minsize))
static int help_one(Channel *from) {
    if (help_depth >= HELP_DEPTH) return 0;
    int last = (waiting.channel_waiters & HELP) != 0 || waiting.blocked + 1 == thread_count();
    if (!last && waiting.idle != 0) return 0;
    uint64_t index;
    Channel *kept_channel = 0;
    uint64_t kept_amount = 0;
    Group *group = last ? claim_oldest(&index) : claim_harmless(from, &index, &kept_channel, &kept_amount);
    if (!group) return 0;
    waiting.channel_waiters &= ~HELP;
    ++help_depth;
    unlock_queue();
    group->run(group->context, index);
    lock(&state.queue_mutex);
    if (kept_channel) kept_channel->kept -= kept_amount;
    release(group, 1, 0);
    --help_depth;
    return 1;
}

/* With `queue_mutex` held: helps or waits until something changed. 0: try again; 2: deadlock. */
__attribute__((noinline, minsize))
static int channel_wait(Channel *from) {
    if (help_one(from)) return 0;
    unsigned epoch = atomic_load_explicit(&state.epoch, memory_order_acquire);
    unsigned verdicts = waiting.verdicts;
    register_blocked(1);
    if (waiting.verdicts != verdicts) return 2;
    unlock_queue();
    sleep_until_progress(epoch);
    lock(&state.queue_mutex);
    return waiting.verdicts != verdicts ? 2 : 0;
}

/* 0: sent; 1: no receiver is left, and the item is still the caller's; 2: deadlock. */
int32_t tsuzuri_channel_send(void *block, const void *item) {
    Channel *channel = block;
    int32_t status = 0;
    lock(&state.queue_mutex);
    for (;;) {
        if (channel->receivers == 0) { status = 1; break; }
        if (channel->count < channel->capacity) {
            __builtin_memcpy(channel_slot(channel, channel->count), item, channel->item_size);
            ++channel->count;
            channel_changed();
            break;
        }
        int handed = 0;
        for (RecvWait *wait = (RecvWait *)(uintptr_t)recv_wait_top; wait; wait = wait->prev) {
            if (wait->channel == channel && !wait->ready) {
                __builtin_memcpy(wait->item, channel_slot(channel, 0), channel->item_size);
                if (++channel->head == channel->capacity) channel->head = 0;
                --channel->count;
                __builtin_memcpy(channel_slot(channel, channel->count), item, channel->item_size);
                ++channel->count;
                wait->ready = 1;
                channel_changed();
                handed = 1;
                break;
            }
        }
        if (handed) break;
        if (channel_wait(0)) { status = 2; break; }
    }
    unlock_queue();
    return status;
}

/* 0: received; 1: empty and no sender is left; 2: deadlock. */
int32_t tsuzuri_channel_recv(void *block, void *item) {
    Channel *channel = block;
    int32_t status = 0;
    RecvWait wait = { channel, item, (RecvWait *)(uintptr_t)recv_wait_top, 0 };
    lock(&state.queue_mutex);
    for (;;) {
        if (wait.ready) break;
        if (channel->count > 0) {
            __builtin_memcpy(item, channel_slot(channel, 0), channel->item_size);
            if (++channel->head == channel->capacity) channel->head = 0;
            --channel->count;
            channel_changed();
            break;
        }
        if (channel->senders == 0) { status = 1; break; }
        recv_wait_top = (uint32_t)(uintptr_t)&wait;
        int dead = channel_wait(channel);
        recv_wait_top = (uint32_t)(uintptr_t)wait.prev;
        if (dead) {
            if (wait.ready) break;
            status = 2;
            break;
        }
    }
    unlock_queue();
    return status;
}

void tsuzuri_channel_clone_sender(void *block) {
    Channel *channel = block;
    lock(&state.queue_mutex);
    ++channel->senders;
    ++channel->owners;
    unlock_queue();
}

/* Releases a sender (kind 0) or a receiver (kind 1). The result is 1 for the owner of the last
   handle, which drops what is left and frees the block. */
int32_t tsuzuri_channel_close(void *block, int32_t kind) {
    Channel *channel = block;
    lock(&state.queue_mutex);
    if (kind == 0) {
        if (--channel->senders == 0) channel_changed();
    } else if (--channel->receivers == 0) {
        channel_changed();
    }
    int32_t last = --channel->owners == 0;
    unlock_queue();
    return last;
}

void tsuzuri_thread_entry(uint32_t worker_id) {
    unsigned desired = atomic_load_explicit(&state.desired, memory_order_acquire);
    if (!worker_id || worker_id >= desired) __builtin_trap();
    atomic_fetch_add_explicit(&state.ready, 1, memory_order_release);
    worker_ready((int32_t)worker_id);
    for (;;) {
        check_failed();
        unsigned epoch;
        if (!join_one(&epoch)) sleep_until_progress(epoch);
    }
}

uint32_t tsuzuri_thread_stack_size(void) { return 262144; }
