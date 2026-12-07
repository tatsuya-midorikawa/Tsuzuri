// PR09 の計測（docs/benchmarks.md「長さの非負の事実（PR09）」）。
// 使い方: tsuzuri build benchmarks/length_facts --emit header -o m.h
//         tsuzuri build benchmarks/length_facts --emit object -O3 -o m.o
//         clang -O2 -I. benchmarks/length_facts/bench.c m.o -o bench && ./bench [limit]
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include "m.h"

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}

int main(int argc, char **argv) {
    int64_t count = 1 << 20;
    uint8_t *data = malloc((size_t)count);
    uint64_t state = 88172645463325252ull;
    // Text-like bytes: words of a small vocabulary separated by spaces, so that the chains find matches.
    for (int64_t i = 0; i < count;) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        int word = (int)(state % 64);
        int length = 3 + (int)((state >> 8) % 6);
        for (int k = 0; k < length && i < count; ++k) data[i++] = (uint8_t)('a' + (word * 7 + k * 3) % 26);
        if (i < count) data[i++] = ' ';
    }
    int64_t limit = argc > 1 ? atoll(argv[1]) : 16;
    for (int pass = 0; pass < 2; ++pass) {
        double best = 1e30;
        int64_t sink = 0;
        for (int round = 0; round < 7; ++round) {
            double start = now();
            sink += tz_run(data, count, limit);
            double elapsed = now() - start;
            if (elapsed < best) best = elapsed;
        }
        printf("run %8.3f ms (checksum %lld)\n", best, (long long)sink);
    }
    free(data);
    return 0;
}
