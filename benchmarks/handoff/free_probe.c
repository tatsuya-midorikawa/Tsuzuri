// Counts the calls that reach the C library's free, the null ones apart from the others, and prints them when the program exits:
//   free_probe: null=<N> nonnull=<M>
// benchmarks/run-handoff.mjs builds this file as a shared library and loads it into the program it measures. On macOS
// (DYLD_INSERT_LIBRARIES) dyld binds every other image's free to probe_free; on Linux (LD_PRELOAD) the dynamic linker finds this
// free before the C library's.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static _Atomic uint64_t null_calls, nonnull_calls;

static void count(const void *pointer) {
    atomic_fetch_add_explicit(pointer ? &nonnull_calls : &null_calls, 1, memory_order_relaxed);
}

#ifdef __APPLE__
static void probe_free(void *pointer) {
    count(pointer);
    free(pointer);
}

__attribute__((used, section("__DATA,__interpose")))
static const struct { void (*replacement)(void *); void (*replaced)(void *); } interpose_free = { probe_free, free };
#else
static void (*next_free)(void *);

// Other constructors may free before this one runs, so free looks the function up too.
__attribute__((constructor)) static void find_next_free(void) {
    if (!next_free) *(void **)&next_free = dlsym(RTLD_NEXT, "free");
}

void free(void *pointer) {
    count(pointer);
    find_next_free();
    next_free(pointer);
}
#endif

__attribute__((destructor)) static void report(void) {
    // Read both counts before formatting, which may call free itself.
    const unsigned long long nulls = atomic_load_explicit(&null_calls, memory_order_relaxed);
    const unsigned long long others = atomic_load_explicit(&nonnull_calls, memory_order_relaxed);
    fprintf(stderr, "free_probe: null=%llu nonnull=%llu\n", nulls, others);
}
