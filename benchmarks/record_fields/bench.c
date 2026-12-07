// PR16 の計測（docs/benchmarks.md「レコードの配列フィールドの Scoped noalias（PR16）」）。
// tokens・filter_up・quantize・columns を noinline にして、状態をポインターの先から読む単独の関数として測る
// （呼び出し元へ inline すると、LLVM が確保の別名関係を自分で知り、PR16 の事実は要らなくなる）。
// 使い方: tsuzuri build benchmarks/record_fields --emit header -o m.h
//         tsuzuri build benchmarks/record_fields --emit llvm -O3 -o m.ll
//         sed -E '/^define internal .*@tz\.fn\.Main\.(tokens|filter_up|quantize|columns)\(/ s/\) nounwind/) nounwind noinline/' m.ll > k.ll
//         clang -O3 -c -x ir k.ll -o m.o
//         clang -O2 -I. benchmarks/record_fields/bench.c m.o -o bench && ./bench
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
    int64_t count = 1 << 22, width = 4096, rows = 1 << 20;
    uint8_t *data = malloc((size_t)count);
    uint64_t state = 88172645463325252ull;
    for (int64_t i = 0; i < count; ++i) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data[i] = (uint8_t)(state >> 24);
    }
    double best[5] = {1e30, 1e30, 1e30, 1e30, 1e30};
    int64_t sums[5] = {0, 0, 0, 0, 0};
    for (int round = 0; round < 7; ++round) {
        double t[6];
        t[0] = now();
        sums[0] = tz_run_tokens(data, count);
        t[1] = now();
        sums[1] = tz_run_filter(data, count, width);
        t[2] = now();
        sums[2] = tz_run_quantize(data, count);
        t[3] = now();
        sums[3] = tz_run_columns(data, rows, 1);
        t[4] = now();
        sums[4] = tz_run_columns(data, rows, 21);
        t[5] = now();
        for (int k = 0; k < 5; ++k)
            if (t[k + 1] - t[k] < best[k]) best[k] = t[k + 1] - t[k];
    }
    // columns: one round of the kernel, the difference of 21 rounds and 1 round over 20.
    printf("tokens %8.3f ms  filter_up %8.3f ms  quantize %8.3f ms  columns %8.3f ms  (checksums %lld %lld %lld %lld)\n",
           best[0], best[1], best[2], (best[4] - best[3]) / 20, (long long)sums[0], (long long)sums[1],
           (long long)sums[2], (long long)sums[4]);
    free(data);
    return 0;
}
