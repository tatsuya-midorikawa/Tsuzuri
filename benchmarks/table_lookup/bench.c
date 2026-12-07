// PR10 の計測（docs/benchmarks.md「assert・マスク・配列フィールドの境界検査除去（PR10）」）。
// compress と decode を noinline にして、状態をポインターの先から読む単独の関数として測る
// （tz_run へ inline すると、状態の欄がレジスターに載り、LLVM が自分で検査を消す）。
// 使い方: tsuzuri build benchmarks/table_lookup --emit header -o m.h
//         tsuzuri build benchmarks/table_lookup --emit llvm -O3 -o m.ll
//         sed -E '/^define internal .*@tz\.fn\.Main\.(compress|decode)\(/ s/\) nounwind/) nounwind noinline/' m.ll > k.ll
//         clang -O3 -c -x ir k.ll -o m.o
//         clang -O2 -I. benchmarks/table_lookup/bench.c m.o -o bench && ./bench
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

int main(void) {
    int64_t count = 1 << 22;
    uint8_t *data = malloc((size_t)count);
    uint64_t state = 88172645463325252ull;
    for (int64_t i = 0; i < count; ++i) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data[i] = (uint8_t)(state >> 24);
    }
    int64_t size = 4096;
    int64_t *table = malloc((size_t)size * sizeof *table);
    for (int64_t i = 0; i < size; ++i) table[i] = (i * 7) & 255;
    for (int pass = 0; pass < 2; ++pass) {
        double best = 1e30;
        int64_t sink = 0;
        for (int round = 0; round < 7; ++round) {
            double start = now();
            sink += tz_run(data, count, table, size, size - 1);
            double elapsed = now() - start;
            if (elapsed < best) best = elapsed;
        }
        printf("run %8.3f ms (checksum %lld)\n", best, (long long)sink);
    }
    free(table);
    free(data);
    return 0;
}
