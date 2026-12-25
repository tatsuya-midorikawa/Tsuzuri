/* Unit tests of the trap boundary runtime (E14 Phase 2): src/runtime/trap.c, with the Parallel of the
   tzroutine scheduler (src/runtime/tzroutine.c, TZ12), which inside a boundary runs every index on the
   calling thread. Every allocation is counted, so each case ends with the number of live blocks,
   which must be zero once the host has released its results.
   Usage: trap_boundary_runtime */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
/* The checks are assertions: some toolchains define NDEBUG for optimized builds. */
#undef NDEBUG
#include <assert.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static atomic_long live, total;
static atomic_long fail_after = -1;

static int allocation_fails(void) {
    return atomic_load(&fail_after) >= 0 && atomic_fetch_sub(&fail_after, 1) == 0;
}

static void *counted_malloc(size_t size) {
    if (allocation_fails()) return NULL;
    void *pointer = malloc(size);
    if (pointer) {
        atomic_fetch_add(&live, 1);
        atomic_fetch_add(&total, 1);
    }
    return pointer;
}

static void counted_free(void *pointer) {
    if (!pointer) return;
    atomic_fetch_sub(&live, 1);
    free(pointer);
}

static void *counted_realloc(void *pointer, size_t size) {
    return allocation_fails() ? NULL : realloc(pointer, size);
}

#define TZ_TRAP_MALLOC counted_malloc
#define TZ_TRAP_FREE counted_free
#define TZ_TRAP_REALLOC counted_realloc
#define TZ_TRAP_API
#define TZ_TRAP_BOUNDARY
#include "../src/runtime/trap.c"
#include "../src/runtime/tzroutine.c"

static unsigned checks;
#define CHECK(condition) do { assert(condition); ++checks; } while (0)

struct work {
    long count;
    void *result;
};

/* Allocates `count` blocks, frees all but the first, which stays as the result for the host. */
static void finish(void *argument) {
    struct work *work = argument;
    for (long index = 0; index < work->count; ++index) {
        unsigned char *block = tsuzuri_tracked_malloc(16 + (size_t)index);
        assert(block && (uintptr_t)block % 16 == 0);
        memset(block, 0x5a, 16 + (size_t)index);
        if (index == 0) work->result = block;
        else tsuzuri_tracked_free(block);
    }
}

/* Allocates `count` blocks, frees a third of them, grows one, then traps with nothing released. */
static void trapping(void *argument) {
    struct work *work = argument;
    for (long index = 0; index < work->count; ++index) {
        void *block = tsuzuri_tracked_malloc(32 + (size_t)index);
        assert(block);
        if (index % 3 == 0) tsuzuri_tracked_free(block);
    }
    unsigned char *grown = tsuzuri_tracked_malloc(8);
    memset(grown, 0x33, 8);
    grown = tsuzuri_tracked_realloc(grown, 4096);
    assert(grown && grown[7] == 0x33);
    tsuzuri_trap_raise(42, 3);
    assert(!"a trap inside a boundary must not return");
}

static int ran_inner;

static void inner_boundary(void *argument) {
    (void)argument;
    ran_inner = 1;
}

static void reenter(void *argument) {
    tsuzuri_trap_info trap = { 0, 0 };
    CHECK(tsuzuri_boundary_run(inner_boundary, argument, &trap) == 2);
    CHECK(!ran_inner);
    struct work *work = argument;
    work->result = tsuzuri_tracked_malloc(24);
}

static int32_t run(void (*thunk)(void *), struct work *work, tsuzuri_trap_info *trap) {
    trap->site = 0;
    trap->kind = 0;
    return tsuzuri_boundary_run(thunk, work, trap);
}

struct plan {
    uint64_t trap_at[3];
    uint64_t fail_at;
    atomic_uint started;
    atomic_uint trapped;
    int wait;
};

static void leak_and_trap(struct plan *plan, uint64_t index) {
    for (unsigned slot = 0; slot < 3; ++slot) {
        if (plan->trap_at[slot] == index) {
            tsuzuri_tracked_malloc(48);
            atomic_store(&plan->trapped, 1);
            tsuzuri_trap_raise((uint32_t)(1000 + index), 4);
            assert(!"a trap inside a group item must not return");
        }
    }
}

static void item(void *context, uint64_t index) {
    struct plan *plan = context;
    atomic_fetch_add(&plan->started, 1);
    void *scratch = tsuzuri_tracked_malloc(64 + (size_t)index);
    leak_and_trap(plan, index);
    tsuzuri_tracked_free(scratch);
}

static struct plan inner_plans[8];

static void outer_item(void *context, uint64_t index) {
    (void)context;
    tsuzuri_tz_parallel(item, &inner_plans[index], 6);
}

struct group {
    uint64_t length;
    struct plan plan;
    int nested;
};

/* Parallel.* inside the boundary: on the calling thread, in index order. */
static void submit(void *argument) {
    struct group *group = argument;
    if (group->nested) tsuzuri_tz_parallel(outer_item, NULL, group->length);
    else tsuzuri_tz_parallel(item, &group->plan, group->length);
}

static int32_t submit_group(struct group *group, tsuzuri_trap_info *trap) {
    trap->site = 0;
    trap->kind = 0;
    atomic_store(&group->plan.started, 0);
    atomic_store(&group->plan.trapped, 0);
    return tsuzuri_boundary_run(submit, group, trap);
}

static struct plan no_traps(void) {
    struct plan plan = { .trap_at = { UINT64_MAX, UINT64_MAX, UINT64_MAX }, .fail_at = UINT64_MAX };
    return plan;
}

static void check_clean(void) { CHECK(atomic_load(&live) == 0); }

static void metadata_edges(void *argument) {
    (void)argument;
    unsigned char *blocks[1024];
    for (unsigned index = 0; index < 1024; ++index) {
        if (index == 16) {
            for (long budget = 0; budget < 3; ++budget) {
                atomic_store(&fail_after, budget);
                CHECK(tsuzuri_tracked_malloc(16) == NULL);
            }
        }
        blocks[index] = tsuzuri_tracked_malloc(16);
        CHECK(blocks[index] != NULL);
        blocks[index][0] = (unsigned char)index;
    }
    for (unsigned index = 0; index < 1024; index += 17) {
        atomic_store(&fail_after, 0);
        CHECK(tsuzuri_tracked_realloc(blocks[index], 64) == NULL);
        CHECK(blocks[index][0] == (unsigned char)index);
        blocks[index] = tsuzuri_tracked_realloc(blocks[index], 64);
        CHECK(blocks[index] != NULL && blocks[index][0] == (unsigned char)index);
    }
    for (unsigned index = 0; index < 1024; ++index) tsuzuri_tracked_free(blocks[index]);
}

static void metadata_failure(void *argument) {
    struct work *work = argument;
    work->result = tsuzuri_tracked_malloc(16);
    CHECK(work->result == NULL);
}

static void single_calls(void) {
    tsuzuri_trap_info trap;
    struct work work = { 5, NULL };

    CHECK(run(finish, &work, &trap) == 0);
    CHECK(work.result && atomic_load(&live) == 1);
    tsuzuri_tracked_free(work.result);
    check_clean();

    work.result = NULL;
    CHECK(run(trapping, &work, &trap) == 1);
    CHECK(trap.site == 42 && trap.kind == 3);
    check_clean();

    work.count = 0;
    CHECK(run(trapping, &work, &trap) == 1 && trap.site == 42);
    CHECK(run(finish, &work, &trap) == 0 && work.result == NULL);
    check_clean();

    /* A host that alternates for a long time leaves nothing behind. */
    for (long round = 0; round < 10000; ++round) {
        work.count = 1 + round % 7;
        work.result = NULL;
        if (round % 2) {
            CHECK(run(trapping, &work, &trap) == 1);
            CHECK(trap.site == 42);
        } else {
            CHECK(run(finish, &work, &trap) == 0);
            tsuzuri_tracked_free(work.result);
        }
        CHECK(atomic_load(&live) == 0);
    }

    /* A second boundary on the same thread is refused and runs nothing. */
    work.result = NULL;
    ran_inner = 0;
    CHECK(run(reenter, &work, &trap) == 0);
    tsuzuri_tracked_free(work.result);
    check_clean();

    /* Without a boundary a raise returns to the caller (the report then ends the process) and
       blocks are untracked. */
    tsuzuri_trap_raise(1, 1);
    void *outside = tsuzuri_tracked_malloc(10);
    CHECK(atomic_load(&live) == 1);
    CHECK(tsuzuri_boundary_owner() == NULL);
    tsuzuri_tracked_free(outside);
    tsuzuri_tracked_free(NULL);
    check_clean();

    /* A block allocated outside a boundary is not freed by the trap of a later one. */
    outside = tsuzuri_tracked_malloc(10);
    work.count = 3;
    CHECK(run(trapping, &work, &trap) == 1);
    CHECK(atomic_load(&live) == 1);
    memset(outside, 1, 10);
    tsuzuri_tracked_free(outside);
    check_clean();

    for (long budget = 0; budget < 3; ++budget) {
        atomic_store(&fail_after, budget);
        CHECK(run(metadata_failure, &work, &trap) == 0);
        check_clean();
    }
    CHECK(run(metadata_edges, &work, &trap) == 0);
    check_clean();
}

static void groups(void) {
    tsuzuri_trap_info trap;
    struct group group = { 64, no_traps(), 0 };
    int64_t before = tsuzuri_tz_count();

    CHECK(submit_group(&group, &trap) == 0);
    CHECK(atomic_load(&group.plan.started) == 64);
    CHECK(tsuzuri_tz_count() == before); /* no helper tzroutine inside a boundary */
    check_clean();

    /* One trapping index: the indices run in order, so it is the last one that started, and the
       call returns status 1 with its site. */
    group.plan.trap_at[0] = 5;
    CHECK(submit_group(&group, &trap) == 1);
    CHECK(trap.site == 1005 && trap.kind == 4);
    CHECK(atomic_load(&group.plan.started) == 6);
    check_clean();

    /* Several: the lowest index traps first. */
    for (unsigned round = 0; round < 200; ++round) {
        group.plan.trap_at[0] = 12;
        group.plan.trap_at[1] = 3;
        group.plan.trap_at[2] = 40;
        CHECK(submit_group(&group, &trap) == 1);
        CHECK(trap.site == 1003);
        CHECK(atomic_load(&live) == 0);
    }

    /* The trapped call leaves the scheduler usable. */
    group.plan = no_traps();
    CHECK(submit_group(&group, &trap) == 0);
    CHECK(atomic_load(&group.plan.started) == 64);
    check_clean();

    /* A trap in a Parallel nested in an index reaches the boundary of the outermost call. */
    group.nested = 1;
    group.length = 8;
    for (unsigned index = 0; index < 8; ++index) inner_plans[index] = no_traps();
    inner_plans[2].trap_at[0] = 1;
    inner_plans[5].trap_at[0] = 4;
    CHECK(submit_group(&group, &trap) == 1);
    CHECK(trap.site == 1001);
    check_clean();
    for (unsigned index = 0; index < 8; ++index) inner_plans[index] = no_traps();
    CHECK(submit_group(&group, &trap) == 0);
    check_clean();
}

struct host {
    unsigned id;
    int failures;
};

static void *host_thread(void *argument) {
    struct host *host = argument;
    tsuzuri_trap_info trap;
    struct group group = { 24, no_traps(), 0 };
    struct work work = { 4, NULL };
    for (unsigned round = 0; round < 300; ++round) {
        switch ((round + host->id) % 4) {
        case 0:
            if (run(finish, &work, &trap) != 0 || !work.result) ++host->failures;
            tsuzuri_tracked_free(work.result);
            break;
        case 1:
            if (run(trapping, &work, &trap) != 1 || trap.site != 42) ++host->failures;
            break;
        case 2:
            group.plan = no_traps();
            if (submit_group(&group, &trap) != 0) ++host->failures;
            break;
        default:
            group.plan = no_traps();
            group.plan.trap_at[0] = (round + host->id) % 24;
            if (submit_group(&group, &trap) != 1 || trap.site != 1000 + (round + host->id) % 24) ++host->failures;
            break;
        }
    }
    return NULL;
}

#if defined(_WIN32)
typedef HANDLE tz_test_thread;
struct tz_test_thread_call {
    void *(*start)(void *);
    void *argument;
};
static DWORD WINAPI tz_test_thread_entry(LPVOID parameter) {
    struct tz_test_thread_call call = *(struct tz_test_thread_call *)parameter;
    free(parameter);
    call.start(call.argument);
    return 0;
}
static int tz_test_thread_start(tz_test_thread *thread, void *(*start)(void *), void *argument) {
    struct tz_test_thread_call *call = malloc(sizeof *call);
    if (!call) return -1;
    call->start = start;
    call->argument = argument;
    *thread = CreateThread(NULL, 0, tz_test_thread_entry, call, 0, NULL);
    if (!*thread) {
        free(call);
        return -1;
    }
    return 0;
}
static int tz_test_thread_join(tz_test_thread thread) {
    DWORD waited = WaitForSingleObject(thread, INFINITE);
    BOOL closed = CloseHandle(thread);
    return waited == WAIT_OBJECT_0 && closed ? 0 : -1;
}
#else
typedef pthread_t tz_test_thread;
static int tz_test_thread_start(tz_test_thread *thread, void *(*start)(void *), void *argument) {
    return pthread_create(thread, NULL, start, argument);
}
static int tz_test_thread_join(tz_test_thread thread) {
    return pthread_join(thread, NULL);
}
#endif

static void concurrent_hosts(void) {
    tz_test_thread threads[6];
    struct host hosts[6];
    for (unsigned index = 0; index < 6; ++index) {
        hosts[index].id = index;
        hosts[index].failures = 0;
        assert(tz_test_thread_start(&threads[index], host_thread, &hosts[index]) == 0);
    }
    for (unsigned index = 0; index < 6; ++index) {
        assert(tz_test_thread_join(threads[index]) == 0);
        CHECK(hosts[index].failures == 0);
    }
    check_clean();
}

struct cross_item {
    void *pointer;
    int mode; /* 0: release, 1: disown + free */
};

static void *cross_worker(void *argument) {
    struct cross_item *item = argument;
    if (item->mode == 0) {
        tsuzuri_tracked_release(item->pointer);
    } else {
        tsuzuri_tracked_disown(item->pointer);
        TZ_TRAP_FREE(item->pointer);
    }
    return NULL;
}

static void cross_release_thunk(void *argument) {
    int mode = *(int *)argument;
    void *block = tsuzuri_tracked_malloc(64);
    assert(block);
    memset(block, 0x42, 64);
    struct cross_item item = { block, mode };
    tz_test_thread worker;
    assert(tz_test_thread_start(&worker, cross_worker, &item) == 0);
    assert(tz_test_thread_join(worker) == 0);
    tsuzuri_trap_raise(77, 1);
}

struct adopt_arg {
    void *pointer;
    int fail_meta;
    int32_t ok;
};

static void adopt_thunk(void *argument) {
    struct adopt_arg *arg = argument;
    if (arg->fail_meta) atomic_store(&fail_after, 0);
    arg->ok = tsuzuri_tracked_adopt(arg->pointer);
    tsuzuri_trap_raise(88, 2);
}

static void *adopt_worker(void *argument) {
    struct adopt_arg *arg = argument;
    tsuzuri_trap_info trap = { 0, 0 };
    assert(tsuzuri_boundary_run(adopt_thunk, arg, &trap) == 1);
    return NULL;
}

static void adopt_owner_thunk(void *argument) {
    int fail_meta = *(int *)argument;
    void *block = tsuzuri_tracked_malloc(48);
    assert(block);
    struct adopt_arg arg = { block, fail_meta, -1 };
    tz_test_thread worker;
    assert(tz_test_thread_start(&worker, adopt_worker, &arg) == 0);
    assert(tz_test_thread_join(worker) == 0);
    CHECK(arg.ok == (fail_meta ? 0 : 1));
    tsuzuri_trap_raise(89, 2);
}

struct swap_shared {
    atomic_uintptr_t slot[4];
    atomic_int finished;
    atomic_int drained;
};

struct swap_worker_arg {
    struct swap_shared *shared;
    unsigned id;
};

static void swap_thunk(void *argument) {
    struct swap_worker_arg *arg = argument;
    unsigned next = (arg->id + 1) % 4;
    for (int round = 0; round < 200; ++round) {
        void *block = tsuzuri_tracked_malloc(32);
        assert(block);
        void *old = (void *)atomic_exchange(&arg->shared->slot[next], (uintptr_t)block);
        if (old) tsuzuri_tracked_release(old);
        void *mine = (void *)atomic_exchange(&arg->shared->slot[arg->id], 0);
        if (mine) tsuzuri_tracked_release(mine);
    }
    /* Wait until all 4 threads leave the exchange loop, then drain while all boundaries are still live. */
    atomic_fetch_add(&arg->shared->finished, 1);
    while (atomic_load(&arg->shared->finished) < 4) {}
    void *left = (void *)atomic_exchange(&arg->shared->slot[arg->id], 0);
    if (left) tsuzuri_tracked_release(left);
    atomic_fetch_add(&arg->shared->drained, 1);
    while (atomic_load(&arg->shared->drained) < 4) {}
    tsuzuri_trap_raise(90, 3);
}

static void *swap_thread(void *argument) {
    struct swap_worker_arg *arg = argument;
    tsuzuri_trap_info trap = { 0, 0 };
    assert(tsuzuri_boundary_run(swap_thunk, arg, &trap) == 1);
    return NULL;
}

static void domain_alloc_thunk(void *argument) {
    void **slot = argument;
    *slot = tsuzuri_tracked_malloc(64);
    assert(*slot);
    memset(*slot, 0x77, 64);
}

static void domain_handover_thunk(void *argument) {
    int mode = *(int *)argument;
    void *block = NULL;
    tsuzuri_trap_info inner_trap = { 0, 0 };
    /* The outer boundary has no tracked blocks yet, so handover must register it. */
    CHECK(tsuzuri_domain_run(domain_alloc_thunk, &block, &inner_trap) == 0);
    CHECK(block != NULL);
    struct cross_item item = { block, mode };
    tz_test_thread worker;
    assert(tz_test_thread_start(&worker, cross_worker, &item) == 0);
    assert(tz_test_thread_join(worker) == 0);
    tsuzuri_trap_raise(91, 5);
}

static void gc80_cross_thread(void) {
    tsuzuri_trap_info trap;
    for (int mode = 0; mode < 2; ++mode) {
        CHECK(tsuzuri_boundary_run(cross_release_thunk, &mode, &trap) == 1);
        CHECK(trap.site == 77 && trap.kind == 1);
        check_clean();
    }
    for (int mode = 0; mode < 2; ++mode) {
        CHECK(tsuzuri_boundary_run(domain_handover_thunk, &mode, &trap) == 1);
        CHECK(trap.site == 91 && trap.kind == 5);
        check_clean();
    }
    for (int fail_meta = 0; fail_meta < 2; ++fail_meta) {
        CHECK(tsuzuri_boundary_run(adopt_owner_thunk, &fail_meta, &trap) == 1);
        CHECK(trap.site == 89 && trap.kind == 2);
        check_clean();
    }
    struct swap_shared shared;
    for (int i = 0; i < 4; ++i) atomic_store(&shared.slot[i], 0);
    atomic_store(&shared.finished, 0);
    atomic_store(&shared.drained, 0);
    tz_test_thread threads[4];
    struct swap_worker_arg args[4];
    for (unsigned i = 0; i < 4; ++i) {
        args[i].shared = &shared;
        args[i].id = i;
        assert(tz_test_thread_start(&threads[i], swap_thread, &args[i]) == 0);
    }
    for (unsigned i = 0; i < 4; ++i) assert(tz_test_thread_join(threads[i]) == 0);
    check_clean();
}

int main(void) {
    single_calls();
    groups();
    concurrent_hosts();
    gc80_cross_thread();
    CHECK(atomic_load(&total) > 1000);
    check_clean();
    printf("trap boundary runtime: %u checks passed\n", checks);
    return 0;
}
